//! Provider-independent, piecewise-linear airborne route proposals.
//! Sampling provides geometry, not flight dynamics or operating permission.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Waypoint {
    pub id: String,
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub altitude_m_msl: f64,
    /// Constant horizontal speed on the outgoing leg.
    pub speed_mps: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AirRouteSpec {
    pub version: u32,
    pub id: String,
    pub airport_id: String,
    pub source: serde_json::Value,
    pub limitations: String,
    pub waypoints: Vec<Waypoint>,
}
impl AirRouteSpec {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == 1 && !self.id.is_empty(),
            "unsupported air route"
        );
        anyhow::ensure!(
            (2..=1000).contains(&self.waypoints.len()),
            "invalid waypoint count"
        );
        let mut ids = std::collections::HashSet::new();
        for p in &self.waypoints {
            anyhow::ensure!(
                !p.id.is_empty() && ids.insert(&p.id),
                "missing or duplicate waypoint ID"
            );
            anyhow::ensure!(
                p.latitude_deg.is_finite()
                    && p.latitude_deg.abs() < 85.0
                    && p.longitude_deg.is_finite()
                    && p.longitude_deg.abs() <= 180.0,
                "invalid coordinates"
            );
            anyhow::ensure!(
                p.altitude_m_msl.is_finite()
                    && (-500.0..=25000.0).contains(&p.altitude_m_msl)
                    && p.speed_mps.is_finite()
                    && (1.0..=400.0).contains(&p.speed_mps),
                "invalid altitude or speed"
            );
        }
        for pair in self.waypoints.windows(2) {
            anyhow::ensure!(
                pair[1].longitude_deg - pair[0].longitude_deg < 180.0
                    && pair[1].longitude_deg - pair[0].longitude_deg > -180.0,
                "dateline crossing unsupported"
            );
            anyhow::ensure!(
                distance(&pair[0], &pair[1]) >= 1.0,
                "zero or short horizontal leg"
            );
        }
        Ok(())
    }
    pub fn duration_seconds(&self) -> anyhow::Result<f64> {
        self.validate()?;
        Ok(self
            .waypoints
            .windows(2)
            .map(|p| distance(&p[0], &p[1]) / p[0].speed_mps)
            .sum())
    }
    pub fn sample(&self, seconds: f64) -> anyhow::Result<Sample> {
        self.validate()?;
        anyhow::ensure!(
            seconds.is_finite() && seconds >= 0.0,
            "invalid elapsed time"
        );
        let mut remaining = seconds;
        for (i, pair) in self.waypoints.windows(2).enumerate() {
            let (a, b) = (&pair[0], &pair[1]);
            let duration = distance(a, b) / a.speed_mps;
            if remaining < duration || i == self.waypoints.len() - 2 {
                let fraction = (remaining / duration).min(1.0);
                let east = (b.longitude_deg - a.longitude_deg)
                    * ((a.latitude_deg + b.latitude_deg) / 2.0).to_radians().cos();
                let north = b.latitude_deg - a.latitude_deg;
                return Ok(Sample {
                    latitude_deg: a.latitude_deg + (b.latitude_deg - a.latitude_deg) * fraction,
                    longitude_deg: a.longitude_deg + (b.longitude_deg - a.longitude_deg) * fraction,
                    altitude_m_msl: a.altitude_m_msl
                        + (b.altitude_m_msl - a.altitude_m_msl) * fraction,
                    heading_true_deg: east.atan2(north).to_degrees().rem_euclid(360.0),
                    leg_index: i,
                    complete: remaining >= duration,
                });
            }
            remaining -= duration;
        }
        unreachable!("validated waypoint count")
    }
}
#[derive(Clone, Debug)]
pub struct Sample {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub altitude_m_msl: f64,
    pub heading_true_deg: f64,
    pub leg_index: usize,
    pub complete: bool,
}
fn distance(a: &Waypoint, b: &Waypoint) -> f64 {
    let north = (b.latitude_deg - a.latitude_deg).to_radians() * 6_371_008.8;
    let east = (b.longitude_deg - a.longitude_deg).to_radians()
        * 6_371_008.8
        * ((a.latitude_deg + b.latitude_deg) / 2.0).to_radians().cos();
    north.hypot(east)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn route() -> AirRouteSpec {
        serde_json::from_str(include_str!("../config/kpdx-local-circuit.json")).unwrap()
    }
    #[test]
    fn route_sampling_preserves_endpoints_and_interpolates_altitude() {
        let r = route();
        let first = r.sample(0.0).unwrap();
        let last = r.sample(r.duration_seconds().unwrap() + 1.0).unwrap();
        assert_eq!(first.latitude_deg, r.waypoints[0].latitude_deg);
        assert!(!first.complete);
        assert!(last.complete);
        assert!((last.longitude_deg - r.waypoints.last().unwrap().longitude_deg).abs() < 1e-10);
        assert_eq!(last.altitude_m_msl, 300.0);
        let a = &r.waypoints[0];
        let b = &r.waypoints[1];
        let mid = r.sample(distance(a, b) / a.speed_mps / 2.0).unwrap();
        assert!((mid.altitude_m_msl - (a.altitude_m_msl + b.altitude_m_msl) / 2.0).abs() < 1e-9);
        let mut time = 0.0;
        for (i, pair) in r.waypoints.windows(2).enumerate() {
            time += distance(&pair[0], &pair[1]) / pair[0].speed_mps;
            let before = r.sample((time - 0.00001).max(0.0)).unwrap();
            let after = r.sample(time + 0.00001).unwrap();
            assert!((before.latitude_deg - after.latitude_deg).abs() < 1e-6);
            assert!((before.altitude_m_msl - after.altitude_m_msl).abs() < 0.01);
            assert!(after.heading_true_deg >= 0.0 && after.heading_true_deg < 360.0);
            assert!(after.leg_index >= i);
        }
    }
    #[test]
    fn rejects_invalid_routes_and_times() {
        let r = route();
        assert!(r.sample(-1.0).is_err());
        assert!(r.sample(f64::NAN).is_err());
        let mut bad = r.clone();
        bad.waypoints[1].id = bad.waypoints[0].id.clone();
        assert!(bad.validate().is_err());
        let mut bad = r.clone();
        bad.waypoints[0].speed_mps = 0.0;
        assert!(bad.validate().is_err());
        let mut bad = r;
        bad.waypoints[1].latitude_deg = f64::NAN;
        assert!(bad.validate().is_err());
    }
}
