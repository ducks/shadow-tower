//! Bounded section-based opposing traffic experiment, not a kinematic pilot.
//! Each tick attempts one configured distance step; rejected moves stay stopped.
use crate::surface::{Busy, Dimensions, Leg, Section, Tracker};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use shadow_sim_core::{Model, Tick};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u8,
    pub step_m: f64,
    pub sections: Vec<Section>,
    /// Directed adjacency supplied by the scenario, not inferred geometry.
    pub connections: Vec<[String; 2]>,
    pub aircraft: Vec<Aircraft>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aircraft {
    pub id: String,
    pub dimensions: Dimensions,
    pub margin_m: f64,
    pub initial_route: String,
    pub routes: BTreeMap<String, Vec<Leg>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub flight_id: String,
    pub section: String,
    pub owner: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub complete: bool,
    pub waits: Vec<Wait>,
    /// Each sorted group is a circular wait, not a timeout or ordinary queue.
    pub cycles: Vec<Vec<String>>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Advance,
    Reroute { flight_id: String, route_id: String },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Moved { flight_id: String, progress_m: f64 },
    Finished { flight_id: String },
    Rerouted { flight_id: String, route_id: String },
    Assessed { report: Report },
}
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    config: Config,
    tick: Tick,
    tracker: Tracker,
    routes: BTreeMap<String, String>,
    finished: BTreeSet<String>,
}
#[derive(Serialize)]
pub struct Snapshot {
    pub tick: Tick,
    pub surface: crate::surface::Snapshot,
    pub routes: BTreeMap<String, String>,
    pub finished: BTreeSet<String>,
    pub report: Report,
}
impl State {
    pub fn new(config: Config) -> Result<Self> {
        ensure!(config.version == 1, "unsupported surface traffic version");
        ensure!(
            config.step_m.is_finite() && config.step_m > 0.0 && config.step_m <= 20.0,
            "invalid step distance"
        );
        ensure!(
            (1..=32).contains(&config.aircraft.len()),
            "invalid aircraft count"
        );
        let mut tracker = Tracker::new(config.sections.clone())?;
        let section_ids: BTreeSet<_> = config.sections.iter().map(|s| &s.id).collect();
        ensure!(
            config
                .connections
                .iter()
                .all(|c| c[0] != c[1] && c.iter().all(|id| section_ids.contains(id))),
            "invalid connection"
        );
        let mut routes = BTreeMap::new();
        for plane in &config.aircraft {
            ensure!(
                !plane.routes.is_empty() && plane.routes.len() <= 16,
                "invalid route count"
            );
            for (name, route) in &plane.routes {
                ensure!(!name.trim().is_empty(), "empty route name");
                ensure!(
                    route.windows(2).all(|w| config
                        .connections
                        .contains(&[w[0].section.clone(), w[1].section.clone()])),
                    "disconnected route"
                );
                let mut check = Tracker::new(config.sections.clone())?;
                check.add_aircraft(&plane.id, route.clone(), plane.dimensions, plane.margin_m)?;
                let length: f64 = route.iter().map(|leg| leg.length_m).sum();
                ensure!(length <= 10000.0, "route too long");
                ensure!(
                    route.last().map(|l| &l.section)
                        == plane
                            .routes
                            .get(&plane.initial_route)
                            .and_then(|r| r.last())
                            .map(|l| &l.section),
                    "reroute must retain destination"
                );
            }
            let route = plane
                .routes
                .get(&plane.initial_route)
                .ok_or_else(|| anyhow::anyhow!("unknown initial route"))?;
            tracker.add_aircraft(&plane.id, route.clone(), plane.dimensions, plane.margin_m)?;
            routes.insert(plane.id.clone(), plane.initial_route.clone());
        }
        Ok(Self {
            config,
            tick: 0,
            tracker,
            routes,
            finished: BTreeSet::new(),
        })
    }
    fn plane(&self, id: &str) -> Result<&Aircraft> {
        self.config
            .aircraft
            .iter()
            .find(|f| f.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown aircraft {id}"))
    }
    fn target(&self, id: &str) -> f64 {
        self.tracker.snapshot().aircraft[id].progress_m + self.config.step_m
    }
    /// Probe the next step without changing reservations. One blocking owner
    /// per aircraft is sufficient to prove a cycle; ordering is deterministic.
    pub fn report(&self) -> Result<Report> {
        let mut waits = vec![];
        for id in self.routes.keys().filter(|id| !self.finished.contains(*id)) {
            let mut probe = self.tracker.clone();
            if let Err(error) = probe.reserve_to(id, self.target(id)) {
                let busy = error
                    .downcast_ref::<Busy>()
                    .ok_or_else(|| anyhow::anyhow!("invalid movement: {error}"))?;
                waits.push(Wait {
                    flight_id: id.clone(),
                    section: busy.section.clone(),
                    owner: busy.owner.clone(),
                });
            }
        }
        let cycles = circular_waits(&waits);
        Ok(Report {
            complete: self.finished.len() == self.routes.len(),
            waits,
            cycles,
        })
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(Snapshot {
            tick: self.tick,
            surface: self.tracker.snapshot(),
            routes: self.routes.clone(),
            finished: self.finished.clone(),
            report: self.report()?,
        })
    }
}

pub struct TrafficModel;
impl Model for TrafficModel {
    type State = State;
    type Action = Action;
    type Event = Event;
    type Error = String;
    fn transition(
        state: &State,
        tick: Tick,
        action: &Action,
    ) -> Result<(State, Vec<Event>), String> {
        let apply = || -> Result<(State, Vec<Event>)> {
            let mut next = state.clone();
            let mut events = vec![];
            match action {
                Action::Advance => {
                    ensure!(
                        state.tick.checked_add(1) == Some(tick),
                        "advance must use the next tick"
                    );
                    for id in state
                        .routes
                        .keys()
                        .filter(|id| !state.finished.contains(*id))
                    {
                        let target = next.target(id);
                        if let Err(error) = next.tracker.reserve_to(id, target) {
                            ensure!(
                                error.downcast_ref::<Busy>().is_some(),
                                "invalid movement: {error}"
                            );
                            continue;
                        }
                        next.tracker.advance(id, target)?;
                        events.push(Event::Moved {
                            flight_id: id.clone(),
                            progress_m: target,
                        });
                        if next.tracker.snapshot().aircraft[id].occupied.is_empty() {
                            next.tracker.finish(id)?;
                            next.finished.insert(id.clone());
                            events.push(Event::Finished {
                                flight_id: id.clone(),
                            });
                        }
                    }
                    next.tick = tick;
                }
                Action::Reroute {
                    flight_id,
                    route_id,
                } => {
                    ensure!(tick == state.tick, "reroute requires the current tick");
                    let report = state.report()?;
                    ensure!(
                        report.cycles.iter().any(|c| c.contains(flight_id)),
                        "aircraft is not in a circular wait"
                    );
                    let plane = state.plane(flight_id)?;
                    let route = plane
                        .routes
                        .get(route_id)
                        .ok_or_else(|| anyhow::anyhow!("unknown configured route"))?;
                    ensure!(state.routes[flight_id] != *route_id, "route already active");
                    next.tracker.reroute(flight_id, route.clone())?;
                    // An escape must permit a next step now, not just rename
                    // the circular wait. Actual movement is a later action.
                    let mut probe = next.tracker.clone();
                    probe.reserve_to(flight_id, next.target(flight_id))?;
                    next.routes.insert(flight_id.clone(), route_id.clone());
                    events.push(Event::Rerouted {
                        flight_id: flight_id.clone(),
                        route_id: route_id.clone(),
                    });
                }
            }
            events.push(Event::Assessed {
                report: next.report()?,
            });
            Ok((next, events))
        };
        apply().map_err(|e| e.to_string())
    }
}

pub(crate) fn circular_waits(waits: &[Wait]) -> Vec<Vec<String>> {
    let edges: BTreeMap<_, _> = waits
        .iter()
        .map(|w| (w.flight_id.clone(), w.owner.clone()))
        .collect();
    let mut cycles = BTreeSet::new();
    for start in edges.keys() {
        let mut path = vec![];
        let mut cursor = start;
        while let Some(owner) = edges.get(cursor) {
            if let Some(index) = path.iter().position(|id| id == cursor) {
                let mut cycle = path[index..].to_vec();
                cycle.sort();
                cycles.insert(cycle);
                break;
            }
            path.push(cursor.clone());
            cursor = owner;
        }
    }
    cycles.into_iter().collect()
}
