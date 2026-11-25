//! A single scripted departure, using configured runway endpoints as approximate geometry.
use crate::domain::{Observation, Runway};

/// Illustrative ground route; its geometry is not airport survey data.
pub struct TaxiPlan {
    route: shadow_tower::ground::GroundRoute,
    hold_seconds: u64,
}
impl TaxiPlan {
    pub fn fictional(runway: &Runway) -> anyhow::Result<Self> {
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
            route,
            hold_seconds: 5,
        })
    }
    pub fn duration_ticks(&self, seconds_per_tick: u64) -> u64 {
        ((self.hold_seconds as f64 + self.route.duration_seconds()) / seconds_per_tick as f64)
            .ceil() as u64
    }
    pub fn frame(&self, elapsed: u64, tick: u64) -> Frame {
        let ground = self
            .route
            .sample(elapsed.saturating_sub(self.hold_seconds) as f64)
            .expect("valid taxi elapsed time");
        Frame {
            observation: Observation {
                icao24: "sim-departure-0".into(),
                callsign: "CASCADE21".into(),
                latitude: ground.position.latitude_deg,
                longitude: ground.position.longitude_deg,
                altitude_m: Some(10.0),
                velocity_ms: Some(if elapsed < self.hold_seconds {
                    0.0
                } else {
                    ground.speed_mps
                }),
                heading_deg: Some(ground.heading_true_deg),
                vertical_rate_ms: Some(0.0),
                on_ground: Some(true),
                callsign_reported: true,
                observed_at: tick,
                source: "simulation".into(),
            },
            phase: if elapsed < self.hold_seconds {
                "at gate"
            } else {
                "taxiing"
            },
            runway_occupied: false,
        }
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
                callsign: "CASCADE21".into(),
                latitude: dest_lat.to_degrees(),
                longitude: (dest_lon.to_degrees() + 180.0).rem_euclid(360.0) - 180.0,
                altitude_m: Some(10.0 + row.altitude_m),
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
        ("on runway", true, true, 0.0, 10.0, 0.0)
    } else if t < 35 {
        let p = (t - 15) as f64 / 20.0;
        ("takeoff roll", true, true, 0.55 * p * p, 10.0, 65.0 * p)
    } else if t < 60 {
        let p = (t - 35) as f64 / 25.0;
        (
            "initial climb",
            true,
            false,
            0.55 + 0.45 * p,
            10.0 + 100.0 * p,
            65.0 + 15.0 * p,
        )
    } else if t < FINISH_SECONDS {
        let p = (t - 60) as f64;
        (
            "climb out",
            false,
            false,
            1.0 + p * 0.03,
            110.0 + 5.0 * p,
            80.0,
        )
    } else {
        ("departure complete", false, false, 3.7, 560.0, 80.0)
    };
    let (lat, lon) = (
        runway.a_lat + (runway.b_lat - runway.a_lat) * progress,
        runway.a_lon + (runway.b_lon - runway.a_lon) * progress,
    );
    Frame {
        observation: Observation {
            icao24: "sim-departure-0".into(),
            callsign: "CASCADE21".into(),
            latitude: lat,
            longitude: lon,
            altitude_m: Some(altitude),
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
