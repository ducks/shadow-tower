//! Deterministic same-direction taxi following on one shared lane.
//! This pilot-motion slice has no merges, crossings, pushback or runway entry.
use crate::surface::{Claim, Dimensions, Section, Tracker};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use shadow_sim_core::{Model, Tick};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub lane_id: String,
    pub length_m: f64,
    pub clearance_width_m: f64,
    pub cell_m: f64,
    pub margin_m: f64,
    pub following_gap_m: f64,
    pub step_seconds: f64,
    pub speed_limit_mps: f64,
    pub acceleration_mps2: f64,
    pub braking_mps2: f64,
    pub hold_points: BTreeMap<String, f64>,
    pub aircraft: Vec<Aircraft>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aircraft {
    pub id: String,
    pub start_m: f64,
    pub dimensions: Dimensions,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Advance,
    Taxi {
        flight_id: String,
        hold_short: String,
    },
    Follow {
        flight_id: String,
        leader_id: String,
        hold_short: String,
    },
    HoldPosition {
        flight_id: String,
    },
    ContinueTaxi {
        flight_id: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    AwaitingInstruction,
    Taxiing,
    Queued,
    HoldingPosition,
    HoldingShort,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AircraftState {
    pub position_m: f64,
    pub speed_mps: f64,
    pub hold_short: Option<String>,
    pub follow: Option<String>,
    pub hold_position: bool,
    pub status: Status,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    InstructionAccepted {
        tick: Tick,
        instruction: Action,
    },
    Motion {
        tick: Tick,
        flight_id: String,
        state: AircraftState,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub tick: Tick,
    pub aircraft: BTreeMap<String, AircraftState>,
    pub claims: BTreeMap<String, Claim>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    config: Config,
    tick: Tick,
    aircraft: BTreeMap<String, AircraftState>,
    tracker: Tracker,
}
fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}
impl State {
    pub fn new(config: Config) -> Result<Self> {
        ensure!(!config.lane_id.is_empty(), "missing lane identity");
        ensure!(
            positive(config.length_m) && config.length_m <= 10000.0,
            "invalid lane length"
        );
        ensure!(
            positive(config.cell_m) && config.cell_m >= 1.0,
            "invalid section length"
        );
        ensure!(positive(config.clearance_width_m), "invalid lane width");
        ensure!(
            config.margin_m.is_finite() && config.margin_m >= 0.0,
            "invalid margin"
        );
        // Prevent cell rounding from consuming the configured physical gap.
        ensure!(
            config.following_gap_m.is_finite()
                && config.following_gap_m > 2.0 * config.margin_m + config.cell_m,
            "following gap must exceed two margins plus section length"
        );
        ensure!(
            positive(config.step_seconds) && config.step_seconds <= 1.0,
            "step must be in (0, 1] seconds"
        );
        ensure!(
            positive(config.speed_limit_mps) && config.speed_limit_mps <= 20.0,
            "invalid taxi speed"
        );
        ensure!(
            positive(config.acceleration_mps2)
                && config.acceleration_mps2 <= 5.0
                && positive(config.braking_mps2)
                && config.braking_mps2 <= 5.0,
            "invalid acceleration or braking"
        );
        ensure!(
            (1..=32).contains(&config.aircraft.len()) && !config.hold_points.is_empty(),
            "invalid aircraft or hold-point count"
        );
        ensure!(
            config
                .hold_points
                .iter()
                .all(|(id, p)| !id.is_empty() && positive(*p) && *p <= config.length_m),
            "invalid hold point"
        );
        let count = (config.length_m / config.cell_m).ceil() as usize;
        let sections = (0..count)
            .map(|i| Section {
                id: format!("{}/{i}", config.lane_id),
                clearance_width_m: config.clearance_width_m,
            })
            .collect();
        let mut tracker = Tracker::new(sections)?;
        let mut aircraft = BTreeMap::new();
        for f in &config.aircraft {
            ensure!(
                !f.id.is_empty() && !aircraft.contains_key(&f.id),
                "invalid or duplicate aircraft"
            );
            let extent = f.dimensions.length_m / 2.0 + config.margin_m;
            ensure!(
                f.start_m.is_finite()
                    && f.start_m >= extent
                    && f.start_m + extent <= config.length_m,
                "aircraft starts outside lane"
            );
            let spans = (0..count)
                .map(|i| {
                    (
                        format!("{}/{i}", config.lane_id),
                        i as f64 * config.cell_m - f.start_m,
                        ((i + 1) as f64 * config.cell_m).min(config.length_m) - f.start_m,
                    )
                })
                .collect();
            tracker.add_spans(&f.id, spans, f.dimensions, config.margin_m)?;
            aircraft.insert(
                f.id.clone(),
                AircraftState {
                    position_m: f.start_m,
                    speed_mps: 0.0,
                    hold_short: None,
                    follow: None,
                    hold_position: false,
                    status: Status::AwaitingInstruction,
                },
            );
        }
        let state = Self {
            config,
            tick: 0,
            aircraft,
            tracker,
        };
        state.validate_spacing()?;
        Ok(state)
    }
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            tick: self.tick,
            aircraft: self.aircraft.clone(),
            claims: self.tracker.claims(),
        }
    }
    fn plan(&self, id: &str) -> &Aircraft {
        self.config
            .aircraft
            .iter()
            .find(|f| f.id == id)
            .expect("known aircraft")
    }
    fn leader(&self, id: &str) -> Option<&str> {
        let position = self.aircraft[id].position_m;
        self.aircraft
            .iter()
            .filter(|(other, s)| other.as_str() != id && s.position_m > position)
            .min_by(|a, b| a.1.position_m.total_cmp(&b.1.position_m))
            .map(|(id, _)| id.as_str())
    }
    pub fn minimum_gap_m(&self) -> Option<f64> {
        self.aircraft
            .keys()
            .filter_map(|id| {
                self.leader(id).map(|leader| {
                    self.aircraft[leader].position_m
                        - self.aircraft[id].position_m
                        - (self.plan(leader).dimensions.length_m
                            + self.plan(id).dimensions.length_m)
                            / 2.0
                })
            })
            .min_by(f64::total_cmp)
    }
    fn validate_spacing(&self) -> Result<()> {
        ensure!(
            self.minimum_gap_m()
                .is_none_or(|gap| gap + 1e-7 >= self.config.following_gap_m),
            "following gap violated"
        );
        Ok(())
    }
    fn stop_distance(&self, speed: f64) -> f64 {
        speed * speed / (2.0 * self.config.braking_mps2)
    }
    fn authorize(&mut self, id: &str, point: &str, leader: Option<&str>) -> Result<()> {
        let flight = self
            .aircraft
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unknown aircraft {id}"))?;
        let target = self
            .config
            .hold_points
            .get(point)
            .ok_or_else(|| anyhow::anyhow!("unknown hold point {point}"))?;
        let limit = target - self.plan(id).dimensions.length_m / 2.0 - self.config.margin_m;
        ensure!(
            limit + 1e-8 >= flight.position_m + self.stop_distance(flight.speed_mps),
            "hold point is behind stopping distance"
        );
        if let Some(leader) = leader {
            ensure!(
                self.leader(id) == Some(leader),
                "follow target must be the immediate aircraft ahead on this lane"
            );
        }
        let flight = self.aircraft.get_mut(id).unwrap();
        flight.hold_short = Some(point.into());
        flight.follow = leader.map(str::to_owned);
        flight.hold_position = false;
        Ok(())
    }
    fn step(&mut self, events: &mut Vec<Event>) -> Result<()> {
        let old = self.aircraft.clone();
        let mut order: Vec<_> = old.keys().cloned().collect();
        order.sort_by(|a, b| {
            old[b]
                .position_m
                .total_cmp(&old[a].position_m)
                .then(a.cmp(b))
        });
        for id in order {
            let previous = &old[&id];
            let plan = self.plan(&id);
            let (start, half) = (plan.start_m, plan.dimensions.length_m / 2.0);
            let mut limit = previous
                .hold_short
                .as_ref()
                .map(|p| self.config.hold_points[p] - half - self.config.margin_m)
                .unwrap_or(previous.position_m);
            // Use the leader's OLD rear position. It may stop immediately; do not
            // rely on a predicted movement or on an earlier instruction in a batch.
            let leader = old
                .iter()
                .filter(|(other, s)| *other != &id && s.position_m > previous.position_m)
                .min_by(|a, b| a.1.position_m.total_cmp(&b.1.position_m));
            let mut blocked_by_leader = false;
            if let Some((leader_id, leader)) = leader {
                let bound = leader.position_m
                    - self.plan(leader_id).dimensions.length_m / 2.0
                    - self.config.following_gap_m
                    - half;
                if bound < limit {
                    limit = bound;
                    blocked_by_leader = true;
                }
            }
            let (distance, speed) = braking_step(
                previous.speed_mps,
                (limit - previous.position_m).max(0.0),
                self.config.step_seconds,
                self.config.speed_limit_mps,
                self.config.acceleration_mps2,
                self.config.braking_mps2,
                previous.hold_position || previous.hold_short.is_none(),
            )?;
            let position = previous.position_m + distance;
            let stopping_at = position + self.stop_distance(speed);
            self.tracker.reserve_to(&id, stopping_at - start)?;
            self.tracker.advance(&id, position - start)?;
            let status = if speed > 0.0 {
                Status::Taxiing
            } else if previous.hold_short.is_none() {
                Status::AwaitingInstruction
            } else if previous.hold_position {
                Status::HoldingPosition
            } else if blocked_by_leader {
                Status::Queued
            } else {
                Status::HoldingShort
            };
            let flight = self.aircraft.get_mut(&id).unwrap();
            flight.position_m = position;
            flight.speed_mps = speed;
            flight.status = status;
            events.push(Event::Motion {
                tick: self.tick,
                flight_id: id,
                state: flight.clone(),
            });
        }
        self.validate_spacing()
    }
}
pub struct TaxiModel;
impl Model for TaxiModel {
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
            ensure!(
                tick >= state.tick && tick - state.tick <= 100_000,
                "invalid taxi time step"
            );
            let mut next = state.clone();
            let mut events = Vec::new();
            while next.tick < tick {
                next.tick += 1;
                next.step(&mut events)?;
            }
            match action {
                Action::Advance => {}
                Action::Taxi {
                    flight_id,
                    hold_short,
                } => next.authorize(flight_id, hold_short, None)?,
                Action::Follow {
                    flight_id,
                    leader_id,
                    hold_short,
                } => next.authorize(flight_id, hold_short, Some(leader_id))?,
                Action::HoldPosition { flight_id } => {
                    let f = next
                        .aircraft
                        .get_mut(flight_id)
                        .ok_or_else(|| anyhow::anyhow!("unknown aircraft"))?;
                    ensure!(f.hold_short.is_some(), "aircraft has no taxi authorization");
                    f.hold_position = true;
                }
                Action::ContinueTaxi { flight_id } => {
                    let f = next
                        .aircraft
                        .get_mut(flight_id)
                        .ok_or_else(|| anyhow::anyhow!("unknown aircraft"))?;
                    ensure!(
                        f.hold_position && f.hold_short.is_some(),
                        "aircraft is not holding position under a taxi authorization"
                    );
                    f.hold_position = false;
                }
            }
            if !matches!(action, Action::Advance) {
                events.push(Event::InstructionAccepted {
                    tick,
                    instruction: action.clone(),
                });
            }
            Ok((next, events))
        };
        apply().map_err(|e| e.to_string())
    }
}

/// Integrate one bounded acceleration/braking step, retaining stopping room.
/// Returns distance travelled and final speed. Callers supply a conservative
/// forward limit and must reserve the resulting braking envelope atomically.
pub(crate) fn braking_step(
    v: f64,
    available: f64,
    dt: f64,
    speed_limit: f64,
    acceleration: f64,
    brake: f64,
    held: bool,
) -> Result<(f64, f64)> {
    let minimum = (v - brake * dt).max(0.0);
    let maximum = if held {
        minimum
    } else {
        (v + acceleration * dt).min(speed_limit)
    };
    let distance = |speed: f64| {
        if speed == 0.0 && v < brake * dt {
            v * v / (2.0 * brake)
        } else {
            (v + speed) * dt / 2.0
        }
    };
    let required = |speed: f64| distance(speed) + speed * speed / (2.0 * brake);
    ensure!(
        required(minimum) <= available + 1e-7,
        "insufficient stopping distance: speed {v}, available {available}, required {}",
        required(minimum)
    );
    let fits = |speed| required(speed) <= available - 1e-8;
    let speed = if fits(maximum) {
        maximum
    } else {
        let (mut low, mut high) = (minimum, maximum);
        for _ in 0..48 {
            let mid = (low + high) / 2.0;
            if fits(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        low
    };
    let speed = if speed < 1e-8 { 0.0 } else { speed };
    Ok((distance(speed), speed))
}
