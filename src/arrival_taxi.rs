//! Pinned runway exit and stand-arrival movement, released by a separate clearance.
use serde::{Deserialize, Serialize};
use shadow_tower::ground::{GroundRoute, GroundRouteSpec};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default = "default_elevation")]
    pub elevation_m: f64,
    pub version: u32,
    pub id: String,
    pub runway: String,
    pub stand: String,
    pub exit: GroundRouteSpec,
    pub taxi: GroundRouteSpec,
    pub provenance: serde_json::Value,
    pub runway_checks: serde_json::Value,
}
fn default_elevation() -> f64 {
    10.0
}
impl Plan {
    #[cfg(test)]
    pub fn load() -> anyhow::Result<Self> {
        let plan: Self = serde_json::from_str(include_str!("../config/kpdx-arrival-taxi.json"))?;
        plan.routes()?;
        Ok(plan)
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        self.routes()?;
        Ok(())
    }
    fn routes(&self) -> anyhow::Result<(GroundRoute, GroundRoute)> {
        anyhow::ensure!(
            self.version == 1
                && !self.id.trim().is_empty()
                && !self.runway.is_empty()
                && !self.stand.is_empty()
                && self.elevation_m.is_finite(),
            "unsupported arrival taxi plan"
        );
        anyhow::ensure!(
            self.exit.waypoints.last() == self.taxi.waypoints.first(),
            "disconnected runway exit"
        );
        let build = |spec| {
            GroundRoute::from_spec(spec)
                .map_err(|e| anyhow::anyhow!("invalid arrival taxi route: {e:?}"))
        };
        Ok((build(self.exit.clone())?, build(self.taxi.clone())?))
    }
    pub fn frame(
        &self,
        mut frame: crate::departure::Frame,
        tick: u64,
        cleared_at: u64,
        step: u64,
    ) -> anyhow::Result<crate::departure::Frame> {
        anyhow::ensure!((1..=15).contains(&step), "invalid arrival taxi step");
        let elapsed =
            tick.checked_sub(cleared_at)
                .and_then(|t| t.checked_mul(step))
                .ok_or_else(|| anyhow::anyhow!("invalid arrival taxi time"))? as f64;
        let (exit, taxi) = self.routes()?;
        let exiting = elapsed < exit.duration_seconds();
        let sample = if exiting {
            exit.sample(elapsed)
        } else {
            taxi.sample(elapsed - exit.duration_seconds())
        }
        .map_err(|e| anyhow::anyhow!("invalid arrival taxi sample: {e:?}"))?;
        let position = if !exiting && sample.complete {
            *self.taxi.waypoints.last().expect("validated taxi route")
        } else {
            sample.position
        };
        frame.observation.latitude = position.latitude_deg;
        frame.observation.longitude = position.longitude_deg;
        frame.observation.altitude_m = Some(self.elevation_m);
        frame.observation.velocity_ms = Some(sample.speed_mps);
        frame.observation.heading_deg = Some(sample.heading_true_deg);
        frame.observation.vertical_rate_ms = Some(0.0);
        frame.observation.on_ground = Some(true);
        frame.observation.observed_at = tick;
        frame.runway_occupied = exiting;
        frame.phase = if exiting {
            "exiting runway"
        } else if sample.complete {
            "parked"
        } else {
            "taxiing to stand"
        };
        Ok(frame)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn releases_runway_only_after_exit_and_finishes_at_c12() {
        let p = Plan::load().unwrap();
        let (exit, taxi) = p.routes().unwrap();
        let airport: crate::domain::Airport =
            toml::from_str(include_str!("../config/kpdx.toml")).unwrap();
        let base = crate::departure::frame(&airport.runways[0], 150);
        let at = p.frame(base.clone(), 0, 0, 1).unwrap();
        assert!(at.runway_occupied);
        assert_eq!(at.observation.latitude, p.exit.waypoints[0].latitude_deg);
        let before = p
            .frame(base.clone(), exit.duration_seconds().floor() as u64, 0, 1)
            .unwrap();
        assert!(before.runway_occupied);
        let clear = p
            .frame(base.clone(), exit.duration_seconds().ceil() as u64, 0, 1)
            .unwrap();
        assert!(!clear.runway_occupied);
        assert_eq!(clear.phase, "taxiing to stand");
        let parked = p
            .frame(
                base.clone(),
                (exit.duration_seconds() + taxi.duration_seconds()).ceil() as u64,
                0,
                1,
            )
            .unwrap();
        assert_eq!(parked.phase, "parked");
        assert!(!parked.runway_occupied);
        assert_eq!(parked.observation.velocity_ms, Some(0.0));
        let departure: serde_json::Value =
            serde_json::from_str(include_str!("../config/kpdx-c12-departure.json")).unwrap();
        assert_eq!(
            parked.observation.latitude,
            departure["pushback"]["waypoints"][0]["latitude_deg"]
                .as_f64()
                .unwrap()
        );
        // Splitting the rounded route at runway release must preserve its tangent.
        let before = exit.sample(exit.duration_seconds() - 0.001).unwrap();
        let after = taxi.sample(0.001).unwrap();
        let delta =
            (after.heading_true_deg - before.heading_true_deg + 180.0).rem_euclid(360.0) - 180.0;
        assert!(
            delta.abs() < 15.0,
            "runway release heading discontinuity: {delta}"
        );
        assert!(p.frame(base, 9, 10, 1).is_err());
    }
}
