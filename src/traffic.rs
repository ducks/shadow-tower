use crate::domain::{Aircraft, Observation};
use std::collections::BTreeMap;

pub struct Tracker {
    tracks: BTreeMap<String, Aircraft>,
    max_age: u64,
    center: (f64, f64),
}
impl Default for Tracker {
    fn default() -> Self {
        Self {
            tracks: BTreeMap::new(),
            max_age: 30,
            center: (0.0, 0.0),
        }
    }
}
impl Tracker {
    pub fn with_max_age(max_age: u64, airport: &crate::domain::Airport) -> Self {
        Self {
            tracks: BTreeMap::new(),
            max_age,
            center: (airport.latitude, airport.longitude),
        }
    }
    pub fn update(&mut self, observations: Vec<Observation>, now: u64) -> Vec<String> {
        let mut events = Vec::new();
        for o in observations {
            if !o.latitude.is_finite()
                || !o.longitude.is_finite()
                || o.observed_at > now
                || now.saturating_sub(o.observed_at) > self.max_age
            {
                continue;
            }
            let mut phase = if o.on_ground == Some(true) {
                "ground"
            } else if o.source == "simulation" {
                "approach"
            } else if o.source == "synthetic" {
                if o.heading_deg.is_some_and(|h| h > 240.0 && h < 330.0) {
                    "approach"
                } else {
                    "departure"
                }
            } else {
                "airborne / unknown"
            };
            if o.source == "opensky" && o.on_ground == Some(false) {
                if let Some(previous) = self.tracks.get(&o.icao24) {
                    let distance = |lat: f64, lon: f64| {
                        ((lat - self.center.0).powi(2)
                            + (((lon - self.center.1 + 180.0).rem_euclid(360.0) - 180.0)
                                * self.center.0.to_radians().cos())
                            .powi(2))
                        .sqrt()
                            * 111.0
                    };
                    let delta = distance(o.latitude, o.longitude)
                        - distance(
                            previous.observation.latitude,
                            previous.observation.longitude,
                        );
                    if delta < -0.3 && o.vertical_rate_ms.is_some_and(|v| v < -0.5) {
                        phase = "possible arrival";
                    } else if delta > 0.3 && o.vertical_rate_ms.is_some_and(|v| v > 0.5) {
                        phase = "possible departure";
                    }
                }
            }
            match self.tracks.get_mut(&o.icao24) {
                Some(track) if o.observed_at > track.observation.observed_at => {
                    if track.inferred_phase != phase {
                        events.push(format!("{} entered inferred {phase}", o.callsign));
                    }
                    track
                        .trail
                        .push((track.observation.latitude, track.observation.longitude));
                    if track.trail.len() > 18 {
                        track.trail.remove(0);
                    }
                    track.observation = o;
                    track.inferred_phase = phase.into();
                }
                Some(_) => {}
                None => {
                    events.push(format!("{} detected", o.callsign));
                    self.tracks.insert(
                        o.icao24.clone(),
                        Aircraft {
                            observation: o,
                            inferred_phase: phase.into(),
                            trail: vec![],
                            schedule_match: None,
                            assigned_heading_deg: None,
                            assigned_altitude_ft: None,
                            takeoff_cleared: false,
                            flight_id: None,
                        },
                    );
                }
            }
        }
        self.tracks.retain(|_, a| {
            let keep = now.saturating_sub(a.observation.observed_at) <= self.max_age;
            if !keep {
                events.push(format!("{} left coverage", a.observation.callsign));
            }
            keep
        });
        events
    }
    pub fn remove(&mut self, id: &str) {
        self.tracks.remove(id);
    }
    pub fn aircraft(&self) -> Vec<Aircraft> {
        self.tracks.values().cloned().collect()
    }
}

pub fn synthetic(tick: u64) -> Vec<Observation> {
    let t = (tick % 180) as f64;
    [
        ("sim001", "CASCADE21", 0.0),
        ("sim002", "COLUMBIA42", 55.0),
        ("sim003", "TIMBER73", 110.0),
    ]
    .iter()
    .map(|(id, call, offset)| {
        let p = (t + offset) % 180.0;
        let (lat, lon, alt, heading, velocity) = if p < 80.0 {
            (
                45.53 + p * 0.00055,
                -122.42 - p * 0.0015,
                (80.0 - p) * 45.0 + 120.0,
                299.0,
                85.0,
            )
        } else if p < 110.0 {
            (
                45.585 + (p - 80.0) * 0.00007,
                -122.59 - (p - 80.0) * 0.00018,
                10.0,
                299.0,
                8.0,
            )
        } else {
            (
                45.59 + (p - 110.0) * 0.0005,
                -122.61 + (p - 110.0) * 0.0013,
                (p - 110.0) * 42.0 + 30.0,
                119.0,
                90.0,
            )
        };
        Observation {
            icao24: (*id).into(),
            callsign: (*call).into(),
            latitude: lat,
            longitude: lon,
            altitude_m: Some(alt),
            heading_deg: Some(heading),
            velocity_ms: Some(velocity),
            vertical_rate_ms: Some(if p < 80.0 {
                -2.0
            } else if p < 110.0 {
                0.0
            } else {
                2.0
            }),
            on_ground: Some((80.0..110.0).contains(&p)),
            callsign_reported: true,
            observed_at: tick,
            source: "synthetic".into(),
        }
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_stale_and_out_of_order() {
        let mut t = Tracker::default();
        let mut o = synthetic(2).remove(0);
        assert_eq!(t.update(vec![o.clone()], 2).len(), 1);
        o.latitude = 0.0;
        assert!(t.update(vec![o], 2).is_empty());
        assert_ne!(t.aircraft()[0].observation.latitude, 0.0);
        assert!(!t.update(vec![], 33).is_empty());
    }
    #[test]
    fn live_arrival_inference_uses_configured_airport_center() {
        let mut airport = crate::domain::kpdx().unwrap();
        airport.latitude = 35.25;
        airport.longitude = -106.5;
        let mut tracker = Tracker::with_max_age(30, &airport);
        let mut o = synthetic(0).remove(0);
        o.source = "opensky".into();
        o.on_ground = Some(false);
        o.latitude = 35.35;
        o.longitude = airport.longitude;
        o.vertical_rate_ms = Some(-3.0);
        o.observed_at = 1;
        tracker.update(vec![o.clone()], 1);
        o.latitude = 35.30;
        o.observed_at = 2;
        tracker.update(vec![o], 2);
        assert_eq!(tracker.aircraft()[0].inferred_phase, "possible arrival");
    }
    #[test]
    fn synthetic_is_reproducible() {
        assert_eq!(synthetic(42), synthetic(42));
    }
}
