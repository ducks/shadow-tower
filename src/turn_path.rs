//! Constant-speed planar paths with tangent circular turns and bounded bank.
//! This is coordinated-turn geometry, not roll dynamics or a performance model.
use anyhow::ensure;
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point(pub f64, pub f64);
impl Point {
    fn add(self, b: Self) -> Self {
        Self(self.0 + b.0, self.1 + b.1)
    }
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1)
    }
    fn mul(self, k: f64) -> Self {
        Self(self.0 * k, self.1 * k)
    }
    fn dot(self, b: Self) -> f64 {
        self.0 * b.0 + self.1 * b.1
    }
    fn cross(self, b: Self) -> f64 {
        self.0 * b.1 - self.1 * b.0
    }
    fn norm(self) -> f64 {
        self.0.hypot(self.1)
    }
}
#[derive(Clone, Debug)]
enum Shape {
    Line {
        start: Point,
        direction: Point,
    },
    Arc {
        center: Point,
        radius: f64,
        angle: f64,
        sweep: f64,
    },
}
#[derive(Clone, Debug)]
struct Piece {
    shape: Shape,
    length: f64,
    segment: usize,
    transition: Option<usize>,
}
#[derive(Clone, Debug)]
pub(crate) struct Path {
    pieces: Vec<Piece>,
    bank: f64,
}
#[derive(Debug)]
pub(crate) struct Sample {
    pub point: Point,
    pub heading: f64,
    pub bank: f64,
    pub segment: usize,
    pub transition: Option<usize>,
}
impl Path {
    pub fn build(
        points: &[Point],
        allow_turn: &[bool],
        speed: f64,
        bank: f64,
    ) -> anyhow::Result<Self> {
        ensure!(
            points.len() >= 2 && allow_turn.len() == points.len() - 2,
            "invalid turn path"
        );
        let radius = speed * speed / (9.80665 * bank.to_radians().tan());
        ensure!(radius.is_finite() && radius > 0., "invalid turn radius");
        let lengths: Vec<_> = points.windows(2).map(|p| p[1].sub(p[0]).norm()).collect();
        ensure!(
            lengths.iter().all(|l| l.is_finite() && *l >= 1.),
            "invalid turn leg"
        );
        let directions: Vec<_> = points
            .windows(2)
            .zip(&lengths)
            .map(|(p, l)| p[1].sub(p[0]).mul(1. / l))
            .collect();
        let mut trims = vec![0.; points.len()];
        let mut angles = vec![0.; points.len()];
        for i in 1..points.len() - 1 {
            let a = directions[i - 1];
            let b = directions[i];
            let angle = a.cross(b).atan2(a.dot(b));
            ensure!(
                angle.abs() < std::f64::consts::PI - 1e-3,
                "reversal requires different guidance"
            );
            if angle.abs() > 1e-8 {
                ensure!(
                    allow_turn[i - 1],
                    "waypoint passage semantics do not permit this fly-by executor"
                );
            }
            angles[i] = angle;
            trims[i] = radius * (angle.abs() / 2.).tan();
        }
        for i in 0..lengths.len() {
            ensure!(
                trims[i] + trims[i + 1] < lengths[i] - 1.,
                "bank-limited turn does not fit between fixes"
            );
        }
        let mut pieces = vec![];
        for i in 0..lengths.len() {
            let start = points[i].add(directions[i].mul(trims[i]));
            let end = points[i + 1].sub(directions[i].mul(trims[i + 1]));
            pieces.push(Piece {
                shape: Shape::Line {
                    start,
                    direction: directions[i],
                },
                length: lengths[i] - trims[i] - trims[i + 1],
                segment: i,
                transition: None,
            });
            let sweep = angles[i + 1];
            if sweep.abs() > 1e-8 {
                let center =
                    end.add(Point(-directions[i].1, directions[i].0).mul(sweep.signum() * radius));
                let radial = end.sub(center);
                pieces.push(Piece {
                    shape: Shape::Arc {
                        center,
                        radius,
                        angle: radial.1.atan2(radial.0),
                        sweep,
                    },
                    length: radius * sweep.abs(),
                    segment: i,
                    transition: Some(i + 1),
                });
            }
        }
        Ok(Self { pieces, bank })
    }
    pub fn sample(&self, mut distance: f64) -> Sample {
        for (index, piece) in self.pieces.iter().enumerate() {
            if distance < piece.length || index == self.pieces.len() - 1 {
                let distance = distance.clamp(0., piece.length);
                let (point, direction, bank) = match piece.shape {
                    Shape::Line { start, direction } => {
                        (start.add(direction.mul(distance)), direction, 0.)
                    }
                    Shape::Arc {
                        center,
                        radius,
                        angle,
                        sweep,
                    } => {
                        let angle = angle + sweep.signum() * distance / radius;
                        (
                            center.add(Point(angle.cos(), angle.sin()).mul(radius)),
                            Point(-angle.sin(), angle.cos()).mul(sweep.signum()),
                            -sweep.signum() * self.bank,
                        )
                    }
                };
                return Sample {
                    point,
                    heading: direction.0.atan2(direction.1).to_degrees().rem_euclid(360.),
                    bank,
                    segment: piece.segment,
                    transition: piece.transition,
                };
            }
            distance -= piece.length;
        }
        unreachable!()
    }
    /// Analytic first intersection with the circle about the path's origin.
    /// Checks both roots, including arcs whose endpoints are inside the circle.
    pub fn handoff_distance(&self, boundary: f64) -> anyhow::Result<f64> {
        let mut travelled = 0.;
        for piece in &self.pieces {
            let mut candidates = vec![];
            match piece.shape {
                Shape::Line { start, direction } => {
                    let b = start.dot(direction);
                    let disc = b * b - start.dot(start) + boundary * boundary;
                    if disc >= 0. {
                        candidates.extend([-b - disc.sqrt(), -b + disc.sqrt()]);
                    }
                }
                Shape::Arc {
                    center,
                    radius,
                    angle,
                    sweep,
                } => {
                    let c = center.norm();
                    if c > 1e-9 {
                        let ratio =
                            (boundary * boundary - c * c - radius * radius) / (2. * radius * c);
                        if (-1. ..=1.).contains(&ratio) {
                            let base = center.1.atan2(center.0);
                            let delta = ratio.acos();
                            for target in [base - delta, base + delta] {
                                let turn = if sweep > 0. {
                                    (target - angle).rem_euclid(std::f64::consts::TAU)
                                } else {
                                    (angle - target).rem_euclid(std::f64::consts::TAU)
                                };
                                candidates.push(turn * radius);
                            }
                        }
                    } else if (radius - boundary).abs() < 1e-8 {
                        candidates.push(0.);
                    }
                }
            }
            if let Some(distance) = candidates
                .into_iter()
                .filter(|d| *d >= -1e-8 && *d <= piece.length + 1e-8)
                .min_by(f64::total_cmp)
            {
                return Ok(travelled + distance.clamp(0., piece.length));
            }
            travelled += piece.length;
        }
        anyhow::bail!("procedure ends before configured handoff boundary")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn handoff_during_left_and_right_arcs_is_exact() {
        for sign in [-1., 1.] {
            let path = Path::build(
                &[Point(0., 0.), Point(1000., 0.), Point(1000., sign * 1000.)],
                &[true],
                40.,
                25.,
            )
            .unwrap();
            let distance = path.handoff_distance(950.).unwrap();
            let s = path.sample(distance);
            assert!((s.point.norm() - 950.).abs() < 1e-7);
            assert_eq!(s.transition, Some(1));
            assert_eq!(s.bank, -sign * 25.);
            assert!(path.sample(distance - 0.001).point.norm() < 950.);
            assert!(path.sample(distance + 0.001).point.norm() > 950.);
        }
    }
    #[test]
    fn tight_turns_and_reversals_fail_instead_of_shrinking_radius() {
        assert!(Path::build(
            &[Point(0., 0.), Point(100., 0.), Point(100., 100.)],
            &[true],
            100.,
            25.
        )
        .is_err());
        assert!(Path::build(
            &[Point(0., 0.), Point(1000., 0.), Point(0., 0.)],
            &[true],
            40.,
            25.
        )
        .is_err());
        assert!(Path::build(
            &[Point(0., 0.), Point(1000., 0.), Point(1000., 1000.)],
            &[false],
            40.,
            25.
        )
        .is_err());
    }
}
