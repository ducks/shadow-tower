//! Small deterministic flight model for the controllable-arrival experiment.
use crate::domain::Observation;

#[derive(Clone)]
pub struct Arrival {
    observation: Observation,
    target_heading: Option<u16>,
    target_altitude_ft: Option<u16>,
}
impl Arrival {
    pub fn new() -> Self {
        Self::for_plan(0)
    }
    pub fn for_plan(index: usize) -> Self {
        let plan = &crate::scenario::ARRIVALS[index];
        Self {
            observation: Observation {
                icao24: format!("sim-arrival-{index}"),
                callsign: plan.callsign.into(),
                latitude: 45.53,
                longitude: -122.27,
                altitude_m: Some(1800.0),
                velocity_ms: Some(75.0),
                heading_deg: Some(250.0),
                vertical_rate_ms: Some(0.0),
                on_ground: Some(false),
                callsign_reported: true,
                observed_at: 0,
                source: "simulation".into(),
            },
            target_heading: None,
            target_altitude_ft: None,
        }
    }
    pub fn observation(&self) -> &Observation {
        &self.observation
    }
    pub fn target_heading(&self) -> Option<u16> {
        self.target_heading
    }
    pub fn target_altitude_ft(&self) -> Option<u16> {
        self.target_altitude_ft
    }
    pub fn set_altitude(&mut self, altitude_ft: u16) {
        self.target_altitude_ft = Some(altitude_ft);
    }
    pub fn set_heading(&mut self, heading: u16) {
        self.target_heading = Some(heading);
    }
    pub fn step(&mut self, tick: u64) -> Observation {
        let heading = self.observation.heading_deg.unwrap_or(270.0);
        let heading = if let Some(target) = self.target_heading {
            let delta = (f64::from(target) - heading + 540.0).rem_euclid(360.0) - 180.0;
            (heading + delta.clamp(-3.0, 3.0)).rem_euclid(360.0)
        } else {
            heading
        };
        let radians = heading.to_radians();
        let meters = self.observation.velocity_ms.unwrap_or(75.0);
        self.observation.latitude += meters * radians.cos() / 111_000.0;
        self.observation.longitude +=
            meters * radians.sin() / (111_000.0 * self.observation.latitude.to_radians().cos());
        if let Some(target) = self.target_altitude_ft {
            let altitude = self.observation.altitude_m.unwrap_or(1800.0);
            let delta = f64::from(target) * 0.3048 - altitude;
            let step = delta.clamp(-5.08, 5.08); // 1,000 feet per minute.
            self.observation.altitude_m = Some(altitude + step);
            self.observation.vertical_rate_ms = Some(step);
        }
        self.observation.heading_deg = Some(heading);
        self.observation.observed_at = tick;
        self.observation.clone()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn altitude_moves_gradually_and_stops_at_target() {
        let mut a = Arrival::new();
        a.set_altitude(5000);
        let first = a.step(1);
        assert!((first.altitude_m.unwrap() - 1794.92).abs() < 0.0001);
        for tick in 2..=100 {
            a.step(tick);
        }
        let last = a.step(101);
        assert!((last.altitude_m.unwrap() - 1524.0).abs() < 0.0001);
        assert_eq!(last.vertical_rate_ms, Some(0.0));
    }
    #[test]
    fn turn_is_gradual_and_takes_shortest_path_across_north() {
        let mut a = Arrival::new();
        a.observation.heading_deg = Some(359.0);
        a.set_heading(10);
        let first = a.step(1);
        assert_eq!(first.heading_deg, Some(2.0));
        for tick in 2..=5 {
            a.step(tick);
        }
        assert_eq!(a.step(6).heading_deg, Some(10.0));
        assert!(first.longitude > -122.27);
    }
}
