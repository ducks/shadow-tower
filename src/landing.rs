//! Illustrative, clearance-gated approach and rollout. No runway exit is modeled.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub altitude_m_msl: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub version: u32,
    pub id: String,
    pub runway: String,
    pub circuit_route_id: String,
    pub entry: Point,
    pub touchdown: Point,
    pub stop: Point,
    pub entry_speed_mps: f64,
    pub entry_vertical_rate_mps: f64,
    pub touchdown_speed_mps: f64,
    pub source: String,
}
impl Plan {
    pub fn for_route(
        route: &shadow_tower::air_route::AirRouteSpec,
        runway: &crate::domain::Runway,
        settings: &crate::airport_package::Manifest,
    ) -> anyhow::Result<Self> {
        let sample = route.sample(route.duration_seconds()?)?;
        let runway_point = |fraction| Point {
            latitude_deg: runway.a_lat + (runway.b_lat - runway.a_lat) * fraction,
            longitude_deg: runway.a_lon + (runway.b_lon - runway.a_lon) * fraction,
            altitude_m_msl: settings.elevation_m,
        };
        Ok(Self { version:1, id:format!("{}-landing-{}-v1",route.id,settings.radio.runway),
            runway:settings.radio.runway.clone(), circuit_route_id:route.id.clone(),
            entry:Point {latitude_deg:sample.latitude_deg,longitude_deg:sample.longitude_deg,altitude_m_msl:sample.altitude_m_msl},
            touchdown:runway_point(settings.touchdown_fraction),stop:runway_point(settings.rollout_stop_fraction),
            entry_speed_mps:sample.speed_mps,entry_vertical_rate_mps:sample.vertical_rate_mps,
            touchdown_speed_mps:settings.touchdown_speed_mps,
            source:"Illustrative cubic approach and rollout from scenario runway geometry and landing parameters; no aircraft performance validation.".into() })
    }
    fn durations(&self, step: u64) -> (f64, f64) {
        let quantize = |seconds: f64| (seconds / step as f64).ceil() * step as f64;
        (
            quantize(
                distance(&self.entry, &self.touchdown)
                    / ((self.entry_speed_mps + self.touchdown_speed_mps) / 2.0),
            ),
            quantize(2.0 * distance(&self.touchdown, &self.stop) / self.touchdown_speed_mps),
        )
    }
    pub fn frame(
        &self,
        mut frame: crate::departure::Frame,
        tick: u64,
        cleared_at: u64,
        step: u64,
    ) -> anyhow::Result<crate::departure::Frame> {
        anyhow::ensure!((1..=15).contains(&step), "invalid landing step");
        let elapsed = tick
            .checked_sub(cleared_at)
            .and_then(|t| t.checked_mul(step))
            .ok_or_else(|| anyhow::anyhow!("invalid landing time"))? as f64;
        let (approach, rollout) = self.durations(step);
        let (a, b, duration, t, v0, v1, phase, ground) = if elapsed < approach {
            (
                &self.entry,
                &self.touchdown,
                approach,
                elapsed,
                self.entry_speed_mps,
                self.touchdown_speed_mps,
                "final approach",
                false,
            )
        } else {
            (
                &self.touchdown,
                &self.stop,
                rollout,
                (elapsed - approach).min(rollout),
                self.touchdown_speed_mps,
                0.0,
                if elapsed == approach {
                    "touchdown"
                } else if elapsed < approach + rollout {
                    "landing roll"
                } else {
                    "landing complete"
                },
                true,
            )
        };
        let d = distance(a, b);
        let (along, speed) = hermite(0.0, d, v0, v1, t, duration);
        let fraction = (along / d).clamp(0.0, 1.0);
        let (altitude, vertical) = if ground {
            (self.touchdown.altitude_m_msl, 0.0)
        } else {
            hermite(
                self.entry.altitude_m_msl,
                self.touchdown.altitude_m_msl,
                self.entry_vertical_rate_mps,
                0.0,
                t,
                duration,
            )
        };
        frame.observation.latitude = a.latitude_deg + (b.latitude_deg - a.latitude_deg) * fraction;
        frame.observation.longitude =
            a.longitude_deg + (b.longitude_deg - a.longitude_deg) * fraction;
        frame.observation.altitude_m = Some(altitude);
        frame.observation.velocity_ms = Some(speed.max(0.0));
        frame.observation.vertical_rate_ms = Some(vertical);
        frame.observation.heading_deg = Some(
            ((b.longitude_deg - a.longitude_deg)
                * ((a.latitude_deg + b.latitude_deg) / 2.0).to_radians().cos())
            .atan2(b.latitude_deg - a.latitude_deg)
            .to_degrees()
            .rem_euclid(360.0),
        );
        frame.observation.on_ground = Some(ground);
        frame.observation.observed_at = tick;
        frame.phase = phase;
        frame.runway_occupied = true; // Reserved on approach, physically occupied after touchdown.
        Ok(frame)
    }
}
fn distance(a: &Point, b: &Point) -> f64 {
    ((b.latitude_deg - a.latitude_deg).to_radians() * 6_371_008.8).hypot(
        (b.longitude_deg - a.longitude_deg).to_radians()
            * 6_371_008.8
            * ((a.latitude_deg + b.latitude_deg) / 2.0).to_radians().cos(),
    )
}
fn hermite(a: f64, b: f64, va: f64, vb: f64, t: f64, duration: f64) -> (f64, f64) {
    let u = (t / duration).clamp(0.0, 1.0);
    let u2 = u * u;
    let u3 = u2 * u;
    (
        (2.0 * u3 - 3.0 * u2 + 1.0) * a
            + (u3 - 2.0 * u2 + u) * duration * va
            + (-2.0 * u3 + 3.0 * u2) * b
            + (u3 - u2) * duration * vb,
        ((6.0 * u2 - 6.0 * u) * a
            + (3.0 * u2 - 4.0 * u + 1.0) * duration * va
            + (-6.0 * u2 + 6.0 * u) * b
            + (3.0 * u2 - 2.0 * u) * duration * vb)
            / duration,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approach_touches_down_and_stops_on_runway_at_every_supported_step() {
        let route =
            serde_json::from_str(include_str!("../config/kpdx-local-circuit.json")).unwrap();
        let package = crate::airport_package::Package::bundled().unwrap();
        let plan = Plan::for_route(&route, &package.runway, &package.manifest).unwrap();
        let restored: Plan = serde_json::from_str(&serde_json::to_string(&plan).unwrap()).unwrap();
        assert_eq!(restored, plan);
        let airport: crate::domain::Airport =
            toml::from_str(include_str!("../config/kpdx.toml")).unwrap();
        let base = crate::departure::frame(&airport.runways[0], 150);
        for step in 1..=15 {
            let mut touchdown = false;
            let mut old_alt = plan.entry.altitude_m_msl;
            let mut complete = None;
            for tick in 10..300 {
                let f = plan.frame(base.clone(), tick, 10, step).unwrap();
                assert!(f.observation.altitude_m.unwrap() >= 10.0 - 1e-9);
                assert!(f.observation.altitude_m.unwrap() <= old_alt + 1e-9);
                assert!(f.observation.velocity_ms.unwrap() >= 0.0);
                old_alt = f.observation.altitude_m.unwrap();
                if tick == 10 {
                    assert!((f.observation.latitude - plan.entry.latitude_deg).abs() < 1e-10);
                    assert_eq!(f.observation.velocity_ms, Some(plan.entry_speed_mps));
                }
                if f.phase == "touchdown" {
                    touchdown = true;
                    assert_eq!(f.observation.on_ground, Some(true));
                    assert!((f.observation.latitude - plan.touchdown.latitude_deg).abs() < 1e-10);
                }
                if f.phase == "landing complete" {
                    complete = Some(f);
                    break;
                }
            }
            let f = complete.unwrap();
            assert!(touchdown && f.runway_occupied);
            assert_eq!(f.observation.velocity_ms, Some(0.0));
            assert_eq!(f.observation.on_ground, Some(true));
            assert!((f.observation.longitude - plan.stop.longitude_deg).abs() < 1e-10);
        }
        assert!(plan.frame(base.clone(), 9, 10, 1).is_err());
        assert!(plan.frame(base, 10, 10, 0).is_err());
    }
}
