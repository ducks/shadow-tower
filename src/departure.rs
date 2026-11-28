//! A single scripted departure, using configured runway endpoints as approximate geometry.
use crate::domain::{Observation, Runway};

/// Illustrative ground route; its geometry is not airport survey data.
pub struct TaxiPlan {
    elevation_m: f64,
    route: shadow_tower::ground::GroundRoute,
    hold_seconds: u64,
    pushback: Option<shadow_tower::ground::GroundRoute>,
    disconnect_seconds: u64,
    lineup: Option<shadow_tower::ground::GroundRoute>,
    provenance: Option<serde_json::Value>,
}
impl TaxiPlan {
    #[cfg(test)]
    pub fn traced() -> anyhow::Result<Self> {
        Self::from_bundle(include_str!("../config/kpdx-taxi-trace.json"), "KPDX", 10.0)
    }
    #[cfg(test)]
    pub fn c12() -> anyhow::Result<Self> {
        Self::from_bundle(
            include_str!("../config/kpdx-c12-departure.json"),
            "KPDX",
            10.0,
        )
    }
    pub fn from_bundle(input: &str, airport: &str, elevation_m: f64) -> anyhow::Result<Self> {
        #[derive(serde::Deserialize)]
        struct Trace {
            version: u32,
            airport_id: String,
            approach: shadow_tower::ground::GroundRouteSpec,
            #[serde(default)]
            pushback: Option<shadow_tower::ground::GroundRouteSpec>,
            #[serde(default)]
            disconnect_seconds: u64,
            lineup: shadow_tower::ground::GroundRouteSpec,
        }
        let json: serde_json::Value = serde_json::from_str(input)?;
        let trace: Trace = serde_json::from_value(json.clone())?;
        anyhow::ensure!(
            trace.version == 1 && trace.airport_id == airport,
            "unsupported taxi trace"
        );
        anyhow::ensure!(
            trace.approach.waypoints.last() == trace.lineup.waypoints.first(),
            "disconnected lineup"
        );
        if let Some(ref pushback) = trace.pushback {
            anyhow::ensure!(
                pushback.waypoints.last() == trace.approach.waypoints.first(),
                "disconnected pushback"
            );
        }
        let pushback = trace
            .pushback
            .map(shadow_tower::ground::GroundRoute::from_spec)
            .transpose()
            .map_err(|e| anyhow::anyhow!("invalid pushback: {e:?}"))?;
        let route = shadow_tower::ground::GroundRoute::from_spec(trace.approach)
            .map_err(|e| anyhow::anyhow!("invalid traced approach: {e:?}"))?;
        let lineup = shadow_tower::ground::GroundRoute::from_spec(trace.lineup)
            .map_err(|e| anyhow::anyhow!("invalid traced lineup: {e:?}"))?;
        Ok(Self {
            elevation_m,
            route,
            hold_seconds: 5,
            pushback,
            disconnect_seconds: trace.disconnect_seconds,
            lineup: Some(lineup),
            provenance: Some(json),
        })
    }
    pub fn source(&self) -> serde_json::Value {
        self.provenance
            .clone()
            .unwrap_or_else(|| serde_json::json!("fictional-demo-v1"))
    }
    pub fn fictional(runway: &Runway, elevation_m: f64) -> anyhow::Result<Self> {
        use shadow_tower::ground::{GroundRoute, Position};
        let points = vec![
            Position {
                latitude_deg: runway.a_lat - 0.002,
                longitude_deg: runway.a_lon - 0.003,
            },
            Position {
                latitude_deg: runway.a_lat - 0.001,
                longitude_deg: runway.a_lon - 0.001,
            },
            Position {
                latitude_deg: runway.a_lat,
                longitude_deg: runway.a_lon,
            },
        ];
        let route = GroundRoute::new(points, 6.0)
            .map_err(|e| anyhow::anyhow!("invalid fictional taxi route: {e:?}"))?;
        Ok(Self {
            elevation_m,
            route,
            hold_seconds: 5,
            pushback: None,
            disconnect_seconds: 0,
            lineup: None,
            provenance: None,
        })
    }
    fn duration_seconds(&self) -> f64 {
        self.hold_seconds as f64
            + self.pushback.as_ref().map_or(0.0, |p| {
                p.duration_seconds() + self.disconnect_seconds as f64
            })
            + self.route.duration_seconds()
    }
    pub fn duration_ticks(&self, seconds_per_tick: u64) -> u64 {
        (self.duration_seconds() / seconds_per_tick as f64).ceil() as u64
    }
    pub fn requires_ground_clearance(&self) -> bool {
        self.pushback.is_some()
    }
    pub fn pushback_ticks(&self, step: u64) -> u64 {
        ((self.hold_seconds as f64
            + self.pushback.as_ref().map_or(0.0, |p| p.duration_seconds())
            + self.disconnect_seconds as f64)
            / step as f64)
            .ceil() as u64
    }
    pub fn taxi_ticks(&self, step: u64) -> u64 {
        (self.route.duration_seconds() / step as f64).ceil() as u64
    }
    pub fn controlled_frame(
        &self,
        control: crate::clearance::State,
        tick: u64,
        step: u64,
    ) -> Frame {
        let Some(pushback_at) = control.pushback_at else {
            let mut frame = self.frame(0, tick);
            frame.phase = "awaiting pushback";
            return frame;
        };
        let pushback_end = self.hold_seconds as f64
            + self
                .pushback
                .as_ref()
                .expect("controlled pushback plan")
                .duration_seconds();
        if let Some(taxi_at) = control.taxi_at {
            return self.frame_at(
                pushback_end
                    + self.disconnect_seconds as f64
                    + tick.saturating_sub(taxi_at) as f64 * step as f64,
                tick,
            );
        }
        let elapsed = tick.saturating_sub(pushback_at) as f64 * step as f64;
        if elapsed < pushback_end + self.disconnect_seconds as f64 {
            return self.frame_at(elapsed, tick);
        }
        let mut frame = self.frame_at(pushback_end, tick);
        frame.phase = "awaiting taxi";
        frame.observation.velocity_ms = Some(0.0);
        frame
    }
    pub fn frame(&self, elapsed: u64, tick: u64) -> Frame {
        self.frame_at(elapsed as f64, tick)
    }
    fn frame_at(&self, elapsed: f64, tick: u64) -> Frame {
        let parked = elapsed < self.hold_seconds as f64;
        let motion = (elapsed - self.hold_seconds as f64).max(0.0);
        let (ground, reverse, phase, stopped) = if let Some(pushback) = &self.pushback {
            let duration = pushback.duration_seconds();
            if parked || motion < duration {
                (
                    pushback.sample(motion).expect("valid time"),
                    true,
                    if parked { "at gate" } else { "pushing back" },
                    parked,
                )
            } else if motion < duration + self.disconnect_seconds as f64 {
                (
                    pushback.sample(duration).expect("valid time"),
                    true,
                    "disconnecting tug",
                    true,
                )
            } else {
                let sample = self
                    .route
                    .sample(motion - duration - self.disconnect_seconds as f64)
                    .expect("valid time");
                (
                    sample,
                    false,
                    if sample.complete {
                        "holding short"
                    } else {
                        "taxiing"
                    },
                    false,
                )
            }
        } else {
            let sample = self.route.sample(motion).expect("valid taxi elapsed time");
            let phase = if self.lineup.is_some() && sample.complete {
                "holding short"
            } else if parked && self.lineup.is_some() {
                "on taxiway"
            } else if parked {
                "at gate"
            } else {
                "taxiing"
            };
            (sample, false, phase, parked)
        };
        Frame {
            observation: Observation {
                icao24: "sim-departure-0".into(),
                callsign: "SIM-DEPARTURE".into(),
                latitude: ground.position.latitude_deg,
                longitude: ground.position.longitude_deg,
                altitude_m: Some(self.elevation_m),
                velocity_ms: Some(if stopped { 0.0 } else { ground.speed_mps }),
                heading_deg: Some(
                    (ground.heading_true_deg + if reverse { 180.0 } else { 0.0 }).rem_euclid(360.0),
                ),
                vertical_rate_ms: Some(0.0),
                on_ground: Some(true),
                callsign_reported: true,
                observed_at: tick,
                source: "simulation".into(),
            },
            phase,
            runway_occupied: false,
        }
    }

    fn cleared_frame(
        &self,
        runway: &Runway,
        elapsed: u64,
        tick: u64,
        model: &MovementModel<'_>,
        cleared: bool,
    ) -> Frame {
        let lineup = self.lineup.as_ref().expect("traced route has lineup");
        if !cleared {
            let mut held = self.frame(self.duration_seconds().ceil() as u64, tick);
            held.phase = "holding short";
            return held;
        }
        let duration = lineup.duration_seconds().ceil() as u64;
        if elapsed < duration {
            let sample = lineup.sample(elapsed as f64).expect("valid elapsed time");
            let mut frame = self.frame(self.hold_seconds, tick);
            frame.observation.latitude = sample.position.latitude_deg;
            frame.observation.longitude = sample.position.longitude_deg;
            frame.observation.heading_deg = Some(sample.heading_true_deg);
            frame.observation.velocity_ms = Some(sample.speed_mps);
            frame.phase = "lining up";
            // Reserve the runway conservatively throughout lineup, including
            // the short approach from the waiting point to the hold marking.
            frame.runway_occupied = true;
            return frame;
        }
        let endpoint = lineup
            .sample(lineup.duration_seconds())
            .expect("valid endpoint")
            .position;
        let mut origin = runway.clone();
        origin.a_lat = endpoint.latitude_deg;
        origin.a_lon = endpoint.longitude_deg;
        let mut result = match model {
            MovementModel::Scripted => frame(&origin, elapsed - duration),
            MovementModel::OpenAp(profile) => profile.frame(&origin, elapsed - duration, true),
        };
        result.observation.observed_at = tick;
        result
    }
}

/// An injected movement model for the departure simulation.
pub enum MovementModel<'a> {
    Scripted,
    OpenAp(&'a OpenApDeparture),
}

/// A proposed simulation step. Callers may persist it before committing state.
pub struct DepartureStep {
    pub state: crate::kernel::DepartureState,
    pub event: crate::kernel::DepartureEvent,
    pub frame: Option<Frame>,
}

/// Calculate a departure step without a server, clock, model call, or storage.
pub fn step(
    state: crate::kernel::DepartureState,
    tick: u64,
    seconds_per_tick: u64,
    runway: &Runway,
    model: MovementModel<'_>,
    taxi: Option<&TaxiPlan>,
) -> Result<DepartureStep, crate::kernel::Rejection> {
    let (state, event) = state.step(tick, seconds_per_tick)?;
    let crate::kernel::DepartureEvent::Stepped {
        elapsed_seconds,
        cleared,
        ..
    } = event
    else {
        unreachable!("departure state step returns a step event")
    };
    let frame = if state.is_due(tick) && !state.is_ready(tick) {
        let elapsed = state.since_release(tick, seconds_per_tick)?;
        Some(
            taxi.ok_or(crate::kernel::Rejection::MissingTaxiRoute)?
                .frame(elapsed, tick),
        )
    } else if state.is_due(tick) && taxi.is_some_and(|p| p.lineup.is_some()) {
        Some(
            taxi.unwrap()
                .cleared_frame(runway, elapsed_seconds, tick, &model, cleared),
        )
    } else if state.is_due(tick) {
        let mut frame = match model {
            MovementModel::Scripted => frame(runway, elapsed_seconds),
            MovementModel::OpenAp(profile) => profile.frame(runway, elapsed_seconds, cleared),
        };
        frame.observation.observed_at = tick;
        Some(frame)
    } else {
        None
    };
    Ok(DepartureStep {
        state,
        event,
        frame,
    })
}

/// An OpenAP scalar climb projected onto the runway heading by Shadow Tower.
#[derive(Clone)]
pub struct OpenApDeparture {
    rows: Vec<openap_rs::ClimbRow>,
    requested_aircraft: String,
    resolved_aircraft: String,
}
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrajectorySource {
    Scripted,
    Openap {
        requested_aircraft: String,
        resolved_aircraft: String,
    },
}
impl OpenApDeparture {
    pub fn from_data(path: &std::path::Path, aircraft: &str) -> anyhow::Result<Self> {
        let db = openap_rs::Database::open(path)?;
        let wrap = db.wrap(aircraft)?;
        let mut rows = Vec::new();
        for row in openap_rs::Climb::from_wrap(&wrap, 1.0, None)?.take(100_000) {
            rows.push(row);
            if row.altitude_m >= 1000.0 {
                break;
            }
        }
        anyhow::ensure!(
            rows.last().is_some_and(|r| r.altitude_m >= 1000.0),
            "OpenAP climb did not reach the simulation exit altitude"
        );
        Ok(Self {
            rows,
            requested_aircraft: wrap.requested_type.clone(),
            resolved_aircraft: wrap.resolved_type.clone(),
        })
    }
    pub fn source(&self) -> TrajectorySource {
        TrajectorySource::Openap {
            requested_aircraft: self.requested_aircraft.clone(),
            resolved_aircraft: self.resolved_aircraft.clone(),
        }
    }
    pub fn frame(&self, runway: &Runway, seconds: u64, cleared: bool) -> Frame {
        let idx = usize::try_from(seconds)
            .unwrap_or(usize::MAX)
            .min(self.rows.len() - 1);
        let row = if cleared {
            self.rows[idx]
        } else {
            self.rows[0]
        };
        let lat = runway.a_lat.to_radians();
        let lon = runway.a_lon.to_radians();
        let bearing = runway.heading_true.to_radians();
        let angular = row.distance_m / 6_371_008.8;
        let dest_lat = (lat.sin() * angular.cos() + lat.cos() * angular.sin() * bearing.cos())
            .clamp(-1.0, 1.0)
            .asin();
        let dest_lon = lon
            + (bearing.sin() * angular.sin() * lat.cos())
                .atan2(angular.cos() - lat.sin() * dest_lat.sin());
        let dlat = (runway.b_lat - runway.a_lat).to_radians();
        let dlon = (runway.b_lon - runway.a_lon).to_radians();
        let a = (dlat / 2.0).sin().powi(2)
            + lat.cos() * runway.b_lat.to_radians().cos() * (dlon / 2.0).sin().powi(2);
        let runway_length = 2.0 * 6_371_008.8 * a.sqrt().asin();
        let on_ground = row.segment != Some(openap_rs::ClimbSegment::InitialClimb)
            && row.altitude_m == 0.0
            && row.vertical_speed_mps == 0.0;
        let phase = if !cleared {
            "on runway"
        } else if idx == self.rows.len() - 1 {
            "departure complete"
        } else if on_ground {
            "takeoff roll"
        } else if row.segment == Some(openap_rs::ClimbSegment::InitialClimb) {
            "initial climb"
        } else {
            "climb out"
        };
        Frame {
            observation: Observation {
                icao24: "sim-departure-0".into(),
                callsign: "SIM-DEPARTURE".into(),
                latitude: dest_lat.to_degrees(),
                longitude: (dest_lon.to_degrees() + 180.0).rem_euclid(360.0) - 180.0,
                altitude_m: Some(runway.elevation_m + row.altitude_m),
                velocity_ms: Some(row.speed_mps),
                heading_deg: Some(runway.heading_true),
                vertical_rate_ms: Some(row.vertical_speed_mps),
                on_ground: Some(on_ground),
                callsign_reported: true,
                observed_at: seconds,
                source: "simulation".into(),
            },
            phase,
            runway_occupied: row.distance_m <= runway_length,
        }
    }
}

pub const FINISH_SECONDS: u64 = 150;
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub observation: Observation,
    pub phase: &'static str,
    pub runway_occupied: bool,
}

pub fn frame(runway: &Runway, seconds: u64) -> Frame {
    let t = seconds.min(FINISH_SECONDS);
    let (phase, runway_occupied, ground, progress, altitude, speed) = if t < 15 {
        ("on runway", true, true, 0.0, 0.0, 0.0)
    } else if t < 35 {
        let p = (t - 15) as f64 / 20.0;
        ("takeoff roll", true, true, 0.55 * p * p, 0.0, 65.0 * p)
    } else if t < 60 {
        let p = (t - 35) as f64 / 25.0;
        (
            "initial climb",
            true,
            false,
            0.55 + 0.45 * p,
            100.0 * p,
            65.0 + 15.0 * p,
        )
    } else if t < FINISH_SECONDS {
        let p = (t - 60) as f64;
        (
            "climb out",
            false,
            false,
            1.0 + p * 0.03,
            100.0 + 5.0 * p,
            80.0,
        )
    } else {
        ("departure complete", false, false, 3.7, 550.0, 80.0)
    };
    let (lat, lon) = (
        runway.a_lat + (runway.b_lat - runway.a_lat) * progress,
        runway.a_lon + (runway.b_lon - runway.a_lon) * progress,
    );
    Frame {
        observation: Observation {
            icao24: "sim-departure-0".into(),
            callsign: "SIM-DEPARTURE".into(),
            latitude: lat,
            longitude: lon,
            altitude_m: Some(runway.elevation_m + altitude),
            velocity_ms: Some(speed),
            heading_deg: Some(runway.heading_true),
            vertical_rate_ms: Some(if !(35..FINISH_SECONDS).contains(&t) {
                0.0
            } else if t < 60 {
                4.0
            } else {
                5.0
            }),
            on_ground: Some(ground),
            callsign_reported: true,
            observed_at: seconds,
            source: "simulation".into(),
        },
        phase,
        runway_occupied,
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn fictional_circuit_starts_at_c12_scripted_departure_endpoint() {
        let airport: crate::domain::Airport =
            toml::from_str(include_str!("../config/kpdx.toml")).unwrap();
        let taxi = TaxiPlan::c12().unwrap();
        let mut runway = airport.runways[0].clone();
        let origin = taxi
            .lineup
            .as_ref()
            .unwrap()
            .sample(taxi.lineup.as_ref().unwrap().duration_seconds())
            .unwrap()
            .position;
        runway.a_lat = origin.latitude_deg;
        runway.a_lon = origin.longitude_deg;
        let end = frame(&runway, FINISH_SECONDS);
        let route: shadow_tower::air_route::AirRouteSpec =
            serde_json::from_str(include_str!("../config/kpdx-local-circuit.json")).unwrap();
        let start = route.sample(0.0).unwrap();
        assert!((start.latitude_deg - end.observation.latitude).abs() < 1e-9);
        assert!((start.longitude_deg - end.observation.longitude).abs() < 1e-9);
        assert_eq!(Some(start.altitude_m_msl), end.observation.altitude_m);
    }
    #[test]
    fn c12_waits_indefinitely_for_each_ground_permission() {
        let p = TaxiPlan::c12().unwrap();
        let state = crate::clearance::State::default();
        let a = p.controlled_frame(state, 1, 1);
        let b = p.controlled_frame(state, 10000, 1);
        assert_eq!(a.phase, "awaiting pushback");
        assert_eq!(a.observation.latitude, b.observation.latitude);
        assert_eq!(b.observation.velocity_ms, Some(0.0));
        let state = state
            .accept(
                crate::clearance::Action::Pushback,
                10001,
                p.pushback_ticks(1),
            )
            .unwrap();
        let a = p.controlled_frame(state, 20000, 1);
        let b = p.controlled_frame(state, 30000, 1);
        assert_eq!(a.phase, "awaiting taxi");
        assert_eq!(a.observation.latitude, b.observation.latitude);
        assert_eq!(b.observation.velocity_ms, Some(0.0));
        assert!(!b.runway_occupied);
        let state = state
            .accept(crate::clearance::Action::Taxi, 30001, p.pushback_ticks(1))
            .unwrap();
        let start = p.controlled_frame(state, 30001, 1);
        assert_eq!(start.phase, "taxiing");
        assert_eq!(start.observation.latitude, b.observation.latitude);
        let end = p.controlled_frame(state, 40000, 1);
        assert_eq!(end.phase, "holding short");
    }

    #[test]
    fn c12_pushback_faces_backward_then_taxis_and_holds_without_jumps() {
        use crate::kernel::{DepartureAction, DepartureState, Rejection};
        let airport = crate::domain::kpdx().unwrap();
        let plan = TaxiPlan::c12().unwrap();
        let ready = plan.duration_ticks(1);
        let mut state = DepartureState::with_ready_tick(0, ready).unwrap();
        let initial = plan.frame(0, 0);
        assert_eq!(initial.phase, "at gate");
        assert_eq!(initial.observation.velocity_ms, Some(0.0));
        let mut previous = initial.observation.clone();
        let mut phases = std::collections::BTreeSet::new();
        for tick in 1..=ready + 20 {
            let result = step(
                state,
                tick,
                1,
                &airport.runways[0],
                MovementModel::Scripted,
                Some(&plan),
            )
            .unwrap();
            state = result.state;
            let f = result.frame.unwrap();
            phases.insert(f.phase);
            assert!(!f.runway_occupied);
            let p = &f.observation;
            let north = (p.latitude - previous.latitude) * 111_200.0;
            let east =
                (p.longitude - previous.longitude) * 111_200.0 * p.latitude.to_radians().cos();
            assert!(north.hypot(east) < 4.1, "position discontinuity at {tick}");
            let heading_change = ((p.heading_deg.unwrap() - previous.heading_deg.unwrap() + 180.0)
                .rem_euclid(360.0)
                - 180.0)
                .abs();
            assert!(
                heading_change < 45.0,
                "heading discontinuity {heading_change} at {tick}"
            );
            if f.phase == "pushing back" && north.hypot(east) > 0.1 {
                let h = p.heading_deg.unwrap().to_radians();
                assert!(
                    east * h.sin() + north * h.cos() < 0.0,
                    "pushback must move tail first"
                );
            }
            if f.phase == "disconnecting tug" || f.phase == "holding short" {
                assert_eq!(p.velocity_ms, Some(0.0));
            }
            previous = p.clone();
        }
        for phase in [
            "pushing back",
            "disconnecting tug",
            "taxiing",
            "holding short",
        ] {
            assert!(phases.contains(phase));
        }
        assert_eq!(
            DepartureState::with_ready_tick(0, ready)
                .unwrap()
                .propose(ready - 1, DepartureAction::GrantTakeoffClearance),
            Err(Rejection::TaxiInProgress)
        );
        let held = plan.frame(ready, ready);
        assert_eq!(held.observation.latitude, previous.latitude);
        let cleared = state
            .propose(ready + 21, DepartureAction::GrantTakeoffClearance)
            .unwrap()
            .0;
        let f = step(
            cleared,
            ready + 21,
            1,
            &airport.runways[0],
            MovementModel::Scripted,
            Some(&plan),
        )
        .unwrap()
        .frame
        .unwrap();
        assert_eq!(f.phase, "lining up");
        assert!(f.runway_occupied);
        assert_eq!(f.observation.latitude, held.observation.latitude);
    }

    #[test]
    fn traced_taxi_waits_for_clearance_and_joins_takeoff_continuously() {
        use crate::kernel::{DepartureAction, DepartureState, Rejection};
        let airport = crate::domain::kpdx().unwrap();
        let runway = &airport.runways[0];
        let taxi = TaxiPlan::traced().unwrap();
        let ready = taxi.duration_ticks(1);
        let mut state = DepartureState::with_ready_tick(0, ready).unwrap();
        assert_eq!(
            state.propose(ready - 1, DepartureAction::GrantTakeoffClearance),
            Err(Rejection::TaxiInProgress)
        );
        let hold = taxi
            .route
            .sample(taxi.route.duration_seconds())
            .unwrap()
            .position;
        for tick in [ready, ready + 20, ready + 1000] {
            let result =
                step(state, tick, 1, runway, MovementModel::Scripted, Some(&taxi)).unwrap();
            state = result.state;
            let f = result.frame.unwrap();
            assert_eq!(f.phase, "holding short");
            assert_eq!(f.observation.latitude, hold.latitude_deg);
            assert_eq!(f.observation.longitude, hold.longitude_deg);
            assert_eq!(f.observation.velocity_ms, Some(0.0));
            assert!(!f.runway_occupied);
        }
        let cleared_tick = ready + 1001;
        state = state
            .propose(cleared_tick, DepartureAction::GrantTakeoffClearance)
            .unwrap()
            .0;
        let lineup = taxi.lineup.as_ref().unwrap();
        let duration = lineup.duration_seconds().ceil() as u64;
        let mut previous = hold;
        for elapsed in 0..=duration {
            let result = step(
                state,
                cleared_tick + elapsed,
                1,
                runway,
                MovementModel::Scripted,
                Some(&taxi),
            )
            .unwrap();
            state = result.state;
            let f = result.frame.unwrap();
            let p = shadow_tower::ground::Position {
                latitude_deg: f.observation.latitude,
                longitude_deg: f.observation.longitude,
            };
            let north = (p.latitude_deg - previous.latitude_deg) * 111_200.0;
            let east = (p.longitude_deg - previous.longitude_deg)
                * 111_200.0
                * p.latitude_deg.to_radians().cos();
            assert!(north.hypot(east) < 4.1, "lineup must not teleport");
            assert!(f.runway_occupied);
            assert_eq!(
                f.phase,
                if elapsed < duration {
                    "lining up"
                } else {
                    "on runway"
                }
            );
            previous = p;
        }
        assert_eq!(
            previous,
            lineup.sample(lineup.duration_seconds()).unwrap().position
        );
        assert_eq!(taxi.source()["route_id"], "kpdx-k-k1-traced-v1");
    }
    use super::*;
    #[test]
    fn headless_departure_repeats_from_schedule_and_actions() {
        use crate::kernel::{DepartureAction, DepartureState};
        let airport = crate::domain::kpdx().unwrap();
        let runway = &airport.runways[0];
        let run = || {
            let mut state = DepartureState::scheduled(2);
            let mut frames = Vec::new();
            for tick in 0..=15 {
                if tick == 3 {
                    state = state
                        .propose(tick, DepartureAction::GrantTakeoffClearance)
                        .unwrap()
                        .0;
                }
                let result = step(state, tick, 15, runway, MovementModel::Scripted, None).unwrap();
                state = result.state;
                frames.push(result.frame);
            }
            frames
        };
        let frames = run();
        assert_eq!(frames, run());
        assert!(frames[0].is_none() && frames[1].is_none());
        assert_eq!(frames[2].as_ref().unwrap().phase, "on runway");
        assert_eq!(frames[4].as_ref().unwrap().phase, "takeoff roll");
        assert_eq!(frames[15].as_ref().unwrap().phase, "departure complete");
    }
    #[test]
    fn openap_frames_follow_rows_and_wait_for_clearance() {
        use openap_rs::{ClimbRow, ClimbSegment};
        let row = |time, distance, altitude, speed, vs, segment| ClimbRow {
            time_s: time,
            distance_m: distance,
            altitude_m: altitude,
            speed_mps: speed,
            vertical_speed_mps: vs,
            segment,
        };
        let profile = OpenApDeparture {
            requested_aircraft: "a320".into(),
            resolved_aircraft: "a320".into(),
            rows: vec![
                row(0.0, 0.0, 0.0, 0.0, 0.0, None),
                row(1.0, 10.0, 0.0, 20.0, 0.0, Some(ClimbSegment::Takeoff)),
                row(
                    2.0,
                    2000.0,
                    20.0,
                    80.0,
                    10.0,
                    Some(ClimbSegment::InitialClimb),
                ),
                row(3.0, 6000.0, 1000.0, 100.0, 10.0, Some(ClimbSegment::PreCas)),
            ],
        };
        let airport = crate::domain::kpdx().unwrap();
        let runway = &airport.runways[0];
        let held = profile.frame(runway, 10, false);
        assert_eq!(held.phase, "on runway");
        assert_eq!(held.observation.velocity_ms, Some(0.0));
        let rolling = profile.frame(runway, 1, true);
        assert_eq!(rolling.phase, "takeoff roll");
        assert_eq!(rolling.observation.velocity_ms, Some(20.0));
        let climbing = profile.frame(runway, 2, true);
        assert_eq!(climbing.phase, "initial climb");
        assert_eq!(climbing.observation.altitude_m, Some(30.0));
        assert_eq!(climbing.observation.vertical_rate_ms, Some(10.0));
        assert!(!climbing.observation.on_ground.unwrap());
        let finished = profile.frame(runway, 99, true);
        assert_eq!(finished.phase, "departure complete");
        assert!(!finished.runway_occupied);
        assert!(finished.observation.longitude > climbing.observation.longitude);
    }
    #[test]
    fn departure_tracks_runway_and_phase_transitions() {
        let airport = crate::domain::kpdx().unwrap();
        let r = &airport.runways[0];
        assert_eq!(frame(r, 0).observation.latitude, r.a_lat);
        assert_eq!(frame(r, 0).phase, "on runway");
        assert!(frame(r, 20).observation.on_ground.unwrap());
        assert!(frame(r, 35).runway_occupied && !frame(r, 35).observation.on_ground.unwrap());
        assert!(!frame(r, 60).runway_occupied);
        assert_eq!(frame(r, 150).phase, "departure complete");
        assert!(
            frame(r, 150).observation.altitude_m.unwrap()
                > frame(r, 60).observation.altitude_m.unwrap()
        );
    }
}
