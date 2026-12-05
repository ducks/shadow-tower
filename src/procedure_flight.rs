//! Bounded geometric execution of VI -> CF -> TF departure branches.
//! No wind, bank-angle dynamics, terrain or airborne separation model.
use crate::{ground::Position, procedures::Branch};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub magnetic_variation_east_deg: f64,
    pub speed_mps: f64,
    pub handoff_distance_nm: f64,
    pub assigned_altitude_m_msl: f64,
    pub climb_rate_mps: f64,
    pub initial_climb_rate_mps: f64,
}
impl Profile {
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.magnetic_variation_east_deg.is_finite()
                && self.magnetic_variation_east_deg.abs() <= 30.
                && self.speed_mps.is_finite()
                && (40. ..=200.).contains(&self.speed_mps)
                && self.assigned_altitude_m_msl.is_finite()
                && (100. ..=10000.).contains(&self.assigned_altitude_m_msl)
                && self.climb_rate_mps.is_finite()
                && (1. ..=20.).contains(&self.climb_rate_mps)
                && self.initial_climb_rate_mps.is_finite()
                && (1. ..=20.).contains(&self.initial_climb_rate_mps),
            "invalid departure profile"
        );
        anyhow::ensure!(
            self.handoff_distance_nm.is_finite()
                && (0.5..=100.).contains(&self.handoff_distance_nm),
            "invalid handoff radius"
        );
        Ok(())
    }
    pub fn validate_branch(&self, branch: &Branch) -> anyhow::Result<()> {
        self.validate()?;
        anyhow::ensure!(
            branch.kind == "departure"
                && branch.legs.len() >= 2
                && branch.legs[0].path_terminator == "VI"
                && branch.legs[1].path_terminator == "CF"
                && branch.legs[2..].iter().all(|l| l.path_terminator == "TF"),
            "unsupported departure leg sequence"
        );
        // Reject restrictions until an executor can demonstrate compliance.
        for leg in &branch.legs {
            anyhow::ensure!(
                leg.altitude_1.is_empty()
                    && leg.altitude_2.is_empty()
                    && leg.speed_limit.is_empty()
                    && leg.turn_direction.is_empty()
                    && leg.vertical_angle.is_empty()
                    && leg.continuations.is_empty(),
                "restricted departure leg requires additional guidance support"
            );
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct Segment {
    pub edge_id: String,
    pub from: Position,
    pub to: Position,
    length_m: f64,
}
#[derive(Clone, Debug)]
pub struct Trajectory {
    pub segments: Vec<Segment>,
    profile: Profile,
    initial_altitude: f64,
    metres_per_lon: f64,
    length_m: f64,
}
#[derive(Debug)]
pub struct Sample {
    pub position: Position,
    pub altitude_m_msl: f64,
    pub heading_true_deg: f64,
    pub vertical_rate_mps: f64,
    pub edge_id: String,
    pub edge_fraction: f64,
    pub complete: bool,
}
const METRES_PER_DEG: f64 = 111195.08;
fn vector(heading: f64) -> (f64, f64) {
    let r = heading.to_radians();
    (r.sin(), r.cos())
}
fn cross(a: (f64, f64), b: (f64, f64)) -> f64 {
    a.0 * b.1 - a.1 * b.0
}
impl Trajectory {
    pub fn compile(
        branch: &Branch,
        start: Position,
        altitude: f64,
        profile: &Profile,
    ) -> anyhow::Result<Self> {
        profile.validate()?;
        anyhow::ensure!(
            start.latitude_deg.is_finite()
                && start.latitude_deg.abs() < 80.
                && start.longitude_deg.is_finite()
                && start.longitude_deg.abs() <= 180.
                && altitude.is_finite()
                && altitude <= profile.assigned_altitude_m_msl,
            "invalid procedure entry"
        );
        profile.validate_branch(branch)?;
        let course = |index: usize| -> anyhow::Result<f64> {
            let raw: f64 = branch.legs[index].magnetic_course.parse()?;
            anyhow::ensure!(
                raw.is_finite() && (0. ..=3600.).contains(&raw),
                "invalid magnetic course"
            );
            Ok(raw / 10. + profile.magnetic_variation_east_deg)
        };
        let scale = METRES_PER_DEG * start.latitude_deg.to_radians().cos();
        let fix = branch.legs[1]
            .fix
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing intercept fix"))?;
        let target = (
            (fix.longitude_deg - start.longitude_deg) * scale,
            (fix.latitude_deg - start.latitude_deg) * METRES_PER_DEG,
        );
        let heading = vector(course(0)?);
        let inbound = vector(course(1)?);
        let denominator = cross(heading, inbound);
        anyhow::ensure!(denominator.abs() > 1e-6, "parallel intercept courses");
        let along = cross(target, inbound) / denominator;
        let inbound_distance = cross(heading, target) / denominator;
        anyhow::ensure!(
            (1. ..=100000.).contains(&along) && (1. ..=100000.).contains(&inbound_distance),
            "intercept is behind aircraft or beyond fix"
        );
        let intercept = Position {
            latitude_deg: start.latitude_deg + heading.1 * along / METRES_PER_DEG,
            longitude_deg: start.longitude_deg + heading.0 * along / scale,
        };
        let mut previous = start;
        let mut segments = vec![];
        for (index, leg) in branch.legs.iter().enumerate() {
            let to = if index == 0 {
                intercept
            } else {
                let f = leg
                    .fix
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing leg fix"))?;
                Position {
                    latitude_deg: f.latitude_deg,
                    longitude_deg: f.longitude_deg,
                }
            };
            let length = ((to.latitude_deg - previous.latitude_deg) * METRES_PER_DEG)
                .hypot((to.longitude_deg - previous.longitude_deg) * scale);
            anyhow::ensure!((1. ..=200000.).contains(&length), "invalid leg length");
            segments.push(Segment {
                edge_id: format!("procedure/{}/{:03}", branch.id, leg.sequence),
                from: previous,
                to,
                length_m: length,
            });
            previous = to;
        }
        // First crossing of the configured control-area boundary, measured from
        // runway-release entry. Keep the rest of the assigned route in segments.
        let radius = profile.handoff_distance_nm * 1852.;
        let mut traversed = 0.;
        let mut handoff = None;
        for segment in &segments {
            let a = (
                (segment.from.longitude_deg - start.longitude_deg) * scale,
                (segment.from.latitude_deg - start.latitude_deg) * METRES_PER_DEG,
            );
            let b = (
                (segment.to.longitude_deg - start.longitude_deg) * scale,
                (segment.to.latitude_deg - start.latitude_deg) * METRES_PER_DEG,
            );
            if b.0.hypot(b.1) >= radius {
                let d = (b.0 - a.0, b.1 - a.1);
                let aa = d.0 * d.0 + d.1 * d.1;
                let bb = 2. * (a.0 * d.0 + a.1 * d.1);
                let cc = a.0 * a.0 + a.1 * a.1 - radius * radius;
                let fraction = (-bb + (bb * bb - 4. * aa * cc).max(0.).sqrt()) / (2. * aa);
                anyhow::ensure!(
                    (0. ..=1.).contains(&fraction),
                    "invalid handoff intersection"
                );
                handoff = Some(traversed + segment.length_m * fraction);
                break;
            }
            traversed += segment.length_m;
        }
        let length_m = handoff
            .ok_or_else(|| anyhow::anyhow!("procedure ends before configured handoff boundary"))?;
        anyhow::ensure!(
            length_m / profile.speed_mps <= 10000.,
            "departure exceeds horizon"
        );
        Ok(Self {
            segments,
            profile: profile.clone(),
            initial_altitude: altitude,
            metres_per_lon: scale,
            length_m,
        })
    }
    pub fn local_path(&self) -> Vec<Position> {
        let mut points = vec![self.segments[0].from];
        let mut remaining = self.length_m;
        for segment in &self.segments {
            if remaining <= segment.length_m {
                points.push(self.sample(self.duration_seconds()).unwrap().position);
                break;
            }
            points.push(segment.to);
            remaining -= segment.length_m;
        }
        points
    }
    pub fn duration_seconds(&self) -> f64 {
        self.length_m / self.profile.speed_mps
    }
    pub fn sample(&self, seconds: f64) -> anyhow::Result<Sample> {
        anyhow::ensure!(
            seconds.is_finite() && seconds >= 0.,
            "invalid trajectory time"
        );
        let elapsed = seconds.min(self.duration_seconds());
        let mut distance = elapsed * self.profile.speed_mps;
        for (index, s) in self.segments.iter().enumerate() {
            if distance < s.length_m || index == self.segments.len() - 1 {
                let fraction = (distance / s.length_m).clamp(0., 1.);
                let altitude = (self.initial_altitude + elapsed * self.profile.climb_rate_mps)
                    .min(self.profile.assigned_altitude_m_msl);
                return Ok(Sample {
                    position: Position {
                        latitude_deg: s.from.latitude_deg
                            + (s.to.latitude_deg - s.from.latitude_deg) * fraction,
                        longitude_deg: s.from.longitude_deg
                            + (s.to.longitude_deg - s.from.longitude_deg) * fraction,
                    },
                    altitude_m_msl: altitude,
                    heading_true_deg: ((s.to.longitude_deg - s.from.longitude_deg)
                        * self.metres_per_lon)
                        .atan2((s.to.latitude_deg - s.from.latitude_deg) * METRES_PER_DEG)
                        .to_degrees()
                        .rem_euclid(360.),
                    vertical_rate_mps: if altitude < self.profile.assigned_altitude_m_msl {
                        self.profile.climb_rate_mps
                    } else {
                        0.
                    },
                    edge_id: s.edge_id.clone(),
                    edge_fraction: fraction,
                    complete: seconds >= self.duration_seconds(),
                });
            }
            distance -= s.length_m;
        }
        unreachable!()
    }
}
