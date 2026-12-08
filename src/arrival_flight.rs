//! Configured synthetic inbound leg and continuous circular hold.
//! This is not a published holding procedure or an airborne separation model.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub entry_latitude_deg: f64,
    pub entry_longitude_deg: f64,
    pub altitude_m_msl: f64,
    pub inbound_heading_deg: f64,
    pub speed_mps: f64,
    pub inbound_seconds: u64,
    pub holding_seconds: u64,
    pub clockwise: bool,
}
#[derive(Clone, Debug)]
pub struct Sample {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub heading_deg: f64,
    pub bank_deg: f64,
}
impl Profile {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.entry_latitude_deg.is_finite()
                && self.entry_latitude_deg.abs() < 80.0
                && self.entry_longitude_deg.is_finite()
                && self.entry_longitude_deg.abs() <= 180.0
                && self.altitude_m_msl.is_finite()
                && (100.0..=5000.0).contains(&self.altitude_m_msl)
                && self.inbound_heading_deg.is_finite()
                && (0.0..360.0).contains(&self.inbound_heading_deg)
                && self.speed_mps.is_finite()
                && (30.0..=150.0).contains(&self.speed_mps)
                && (1..=1800).contains(&self.inbound_seconds)
                && (60..=600).contains(&self.holding_seconds),
            "invalid synthetic arrival profile"
        );
        anyhow::ensure!(
            self.bank_deg().abs() <= 30.0,
            "holding turn exceeds 30 degrees bank"
        );
        Ok(())
    }
    pub fn bank_deg(&self) -> f64 {
        let omega = std::f64::consts::TAU / self.holding_seconds as f64;
        (self.speed_mps * omega / 9.80665).atan().to_degrees()
            * if self.clockwise { 1.0 } else { -1.0 }
    }
    fn point(&self, east: f64, north: f64, heading_deg: f64, bank_deg: f64) -> Sample {
        Sample {
            latitude_deg: self.entry_latitude_deg + north / 111195.080,
            longitude_deg: self.entry_longitude_deg
                + east / (111195.080 * self.entry_latitude_deg.to_radians().cos()),
            heading_deg: heading_deg.rem_euclid(360.0),
            bank_deg,
        }
    }
    pub fn inbound(&self, seconds: f64) -> Sample {
        let distance = (self.inbound_seconds as f64
            - seconds.clamp(0.0, self.inbound_seconds as f64))
            * self.speed_mps;
        let heading = self.inbound_heading_deg.to_radians();
        self.point(
            -distance * heading.sin(),
            -distance * heading.cos(),
            self.inbound_heading_deg,
            0.0,
        )
    }
    pub fn holding(&self, seconds: f64) -> Sample {
        let angle = seconds.rem_euclid(self.holding_seconds as f64) * std::f64::consts::TAU
            / self.holding_seconds as f64;
        let sign = if self.clockwise { 1.0 } else { -1.0 };
        let heading = self.inbound_heading_deg.to_radians();
        let radius = self.speed_mps * self.holding_seconds as f64 / std::f64::consts::TAU;
        let forward = radius * angle.sin();
        let right = sign * radius * (1.0 - angle.cos());
        self.point(
            forward * heading.sin() + right * heading.cos(),
            forward * heading.cos() - right * heading.sin(),
            self.inbound_heading_deg + sign * angle.to_degrees(),
            self.bank_deg(),
        )
    }
}
