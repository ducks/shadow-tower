//! Deterministic movement along a caller-supplied ground route.
//!
//! This is simplified geometry for simulation, not a taxiway database or a
//! model of acceleration, aircraft turning limits, clearance, or conflicts.

/// Geographic position in degrees.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Position {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
}

/// A sampled position along a route. Speeds are in metres per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundState {
    pub position: Position,
    pub heading_true_deg: f64,
    pub speed_mps: f64,
    pub distance_m: f64,
    pub complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteError {
    UnsupportedVersion,
    TooFewPoints,
    InvalidPosition,
    InvalidSpeed,
    DuplicatePoint,
    InvalidTime,
}

/// Portable input for a ground route. The caller owns its provenance and use.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GroundRouteSpec {
    pub version: u32,
    pub speed_mps: f64,
    pub waypoints: Vec<Position>,
}

/// Ordered waypoints and a constant-speed assumption, supplied by the caller.
#[derive(Clone, Debug)]
pub struct GroundRoute {
    points: Vec<Position>,
    segment_lengths: Vec<f64>,
    length_m: f64,
    speed_mps: f64,
}

const EARTH_RADIUS_M: f64 = 6_371_008.8;
fn longitude_delta(from: f64, to: f64) -> f64 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}
pub(crate) fn distance(a: Position, b: Position) -> f64 {
    let lat1 = a.latitude_deg.to_radians();
    let lat2 = b.latitude_deg.to_radians();
    let dlat = lat2 - lat1;
    let dlon = longitude_delta(a.longitude_deg, b.longitude_deg).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.clamp(0.0, 1.0).sqrt().asin()
}
fn heading(a: Position, b: Position) -> f64 {
    let lat1 = a.latitude_deg.to_radians();
    let lat2 = b.latitude_deg.to_radians();
    let dlon = longitude_delta(a.longitude_deg, b.longitude_deg).to_radians();
    (dlon.sin() * lat2.cos())
        .atan2(lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos())
        .to_degrees()
        .rem_euclid(360.0)
}
impl GroundRoute {
    pub fn from_spec(spec: GroundRouteSpec) -> Result<Self, RouteError> {
        if spec.version != 1 {
            return Err(RouteError::UnsupportedVersion);
        }
        Self::new(spec.waypoints, spec.speed_mps)
    }
    pub fn new(points: Vec<Position>, speed_mps: f64) -> Result<Self, RouteError> {
        if points.len() < 2 {
            return Err(RouteError::TooFewPoints);
        }
        if !speed_mps.is_finite() || speed_mps <= 0.0 {
            return Err(RouteError::InvalidSpeed);
        }
        if points.iter().any(|p| {
            !p.latitude_deg.is_finite()
                || !p.longitude_deg.is_finite()
                || !(-90.0..=90.0).contains(&p.latitude_deg)
                || !(-180.0..=180.0).contains(&p.longitude_deg)
        }) {
            return Err(RouteError::InvalidPosition);
        }
        let segment_lengths: Vec<_> = points
            .windows(2)
            .map(|pair| distance(pair[0], pair[1]))
            .collect();
        if segment_lengths.iter().any(|v| *v < 0.001) {
            return Err(RouteError::DuplicatePoint);
        }
        let length_m: f64 = segment_lengths.iter().sum();
        if !length_m.is_finite() || !(length_m / speed_mps).is_finite() {
            return Err(RouteError::InvalidSpeed);
        }
        Ok(Self {
            points,
            segment_lengths,
            length_m,
            speed_mps,
        })
    }
    pub fn length_m(&self) -> f64 {
        self.length_m
    }
    pub fn duration_seconds(&self) -> f64 {
        self.length_m / self.speed_mps
    }

    /// Sample the route after movement begins; after completion the last point is held.
    pub fn sample(&self, elapsed_seconds: f64) -> Result<GroundState, RouteError> {
        if !elapsed_seconds.is_finite() || elapsed_seconds < 0.0 {
            return Err(RouteError::InvalidTime);
        }
        let travelled = (elapsed_seconds * self.speed_mps).min(self.length_m);
        let complete = elapsed_seconds >= self.duration_seconds();
        let mut remaining = travelled;
        for (index, &length) in self.segment_lengths.iter().enumerate() {
            if remaining <= length || index == self.segment_lengths.len() - 1 {
                let a = self.points[index];
                let b = self.points[index + 1];
                let fraction = (remaining / length).clamp(0.0, 1.0);
                return Ok(GroundState {
                    position: Position {
                        latitude_deg: a.latitude_deg + (b.latitude_deg - a.latitude_deg) * fraction,
                        longitude_deg: (a.longitude_deg
                            + longitude_delta(a.longitude_deg, b.longitude_deg) * fraction
                            + 180.0)
                            .rem_euclid(360.0)
                            - 180.0,
                    },
                    heading_true_deg: heading(a, b),
                    speed_mps: if complete { 0.0 } else { self.speed_mps },
                    distance_m: travelled,
                    complete,
                });
            }
            remaining -= length;
        }
        unreachable!("a validated route has at least one segment")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(lat: f64, lon: f64) -> Position {
        Position {
            latitude_deg: lat,
            longitude_deg: lon,
        }
    }
    #[test]
    fn follows_waypoints_and_stops_at_the_end() {
        let route = GroundRoute::new(
            vec![
                point(45.0, -122.0),
                point(45.0, -121.999),
                point(45.001, -121.999),
            ],
            5.0,
        )
        .unwrap();
        let start = route.sample(0.0).unwrap();
        assert!((start.position.longitude_deg + 122.0).abs() < 1e-10);
        assert!(!start.complete && (start.heading_true_deg - 90.0).abs() < 0.01);
        let mid = route.sample(route.duration_seconds() * 0.8).unwrap();
        assert!(mid.position.latitude_deg > 45.0);
        assert!(mid.heading_true_deg < 0.01 || mid.heading_true_deg > 359.99);
        let end = route.sample(route.duration_seconds()).unwrap();
        assert!(end.complete);
        assert!((end.position.latitude_deg - 45.001).abs() < 1e-10);
        assert_eq!(end.speed_mps, 0.0);
        assert_eq!(end, route.sample(route.duration_seconds() + 100.0).unwrap());
    }
    #[test]
    fn rejects_invalid_routes_and_times() {
        assert_eq!(
            GroundRoute::new(vec![point(0.0, 0.0)], 1.0).unwrap_err(),
            RouteError::TooFewPoints
        );
        assert_eq!(
            GroundRoute::new(vec![point(0.0, 0.0), point(0.0, 0.0)], 1.0).unwrap_err(),
            RouteError::DuplicatePoint
        );
        assert_eq!(
            GroundRoute::new(vec![point(91.0, 0.0), point(0.0, 0.0)], 1.0).unwrap_err(),
            RouteError::InvalidPosition
        );
        assert_eq!(
            GroundRoute::new(vec![point(0.0, 0.0), point(1.0, 0.0)], 0.0).unwrap_err(),
            RouteError::InvalidSpeed
        );
        let r = GroundRoute::new(vec![point(0.0, 179.9), point(0.0, -179.9)], 10.0).unwrap();
        assert!(r.length_m() < 23_000.0);
        assert!(r.sample(-1.0).is_err());
        assert!(r.sample(f64::NAN).is_err());
    }
    #[test]
    fn route_spec_can_be_loaded_and_rejects_unknown_versions() {
        let source = "version = 1\nspeed_mps = 5.0\n[[waypoints]]\nlatitude_deg = 45.0\nlongitude_deg = -122.0\n[[waypoints]]\nlatitude_deg = 45.001\nlongitude_deg = -122.0\n";
        let spec: GroundRouteSpec = toml::from_str(source).unwrap();
        assert!(GroundRoute::from_spec(spec.clone()).unwrap().length_m() > 100.0);
        assert_eq!(
            GroundRoute::from_spec(GroundRouteSpec { version: 2, ..spec }).unwrap_err(),
            RouteError::UnsupportedVersion
        );
    }
}
