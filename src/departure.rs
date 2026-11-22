//! A single scripted departure, using configured runway endpoints as approximate geometry.
use crate::domain::{Observation, Runway};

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
