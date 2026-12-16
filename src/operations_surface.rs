//! Optional mapped section tracking for the clearance engine.
use crate::{
    operations::{Flight, Permission, Phase, Rejection},
    surface::{self, Dimensions, Section, Tracker},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// Optional physical start, intermediate clearance/exit point, and endpoint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<crate::ground::Position>,
    pub spans: Vec<(String, f64, f64)>,
    /// Cumulative route distance at each one-second frame, for the two stages.
    pub stages: Vec<Vec<f64>>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Paths {
    pub departure: Route,
    pub arrival: Route,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub following: Option<Following>,
    pub dimensions: Dimensions,
    pub margin_m: f64,
    pub sections: Vec<Section>,
    pub flights: BTreeMap<String, Paths>,
}
impl Plan {
    /// The exact swept resource set at a valid clearance boundary. This is
    /// shared with the relationship graph; it includes both aircraft extents.
    pub(crate) fn required_sections(
        &self,
        id: &str,
        permission: Permission,
    ) -> std::collections::BTreeSet<String> {
        let paths = &self.flights[id];
        let (route, from, to) = match permission {
            Permission::Pushback => (
                &paths.departure,
                0.0,
                *paths.departure.stages[0].last().unwrap(),
            ),
            Permission::TaxiOut => (
                &paths.departure,
                *paths.departure.stages[0].last().unwrap(),
                *paths.departure.stages[1].last().unwrap(),
            ),
            Permission::Land => (&paths.arrival, 0.0, 0.0),
            Permission::TaxiIn => (
                &paths.arrival,
                0.0,
                *paths.arrival.stages[1].last().unwrap(),
            ),
            Permission::Takeoff | Permission::Hold => return Default::default(),
        };
        crate::surface::covered_sections(
            &route.spans,
            from,
            to,
            self.dimensions.length_m / 2.0 + self.margin_m,
        )
    }
}
/// Opt-in departure and arrival rolling reservations. Units are metres and seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Following {
    pub gap_m: f64,
    pub speed_limit_mps: f64,
    pub acceleration_mps2: f64,
    pub braking_mps2: f64,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TaxiMotion {
    pub progress_m: f64,
    pub speed_mps: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Runtime {
    plan: Arc<Plan>,
    tracker: Tracker,
    pub(crate) tick: u64,
}
impl Serialize for Runtime {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.claims().serialize(serializer)
    }
}
fn rejection(error: anyhow::Error) -> Rejection {
    if let Some(busy) = error.downcast_ref::<surface::Busy>() {
        Rejection::ResourceBusy {
            resource: busy.section.clone(),
            owner: busy.owner.clone(),
        }
    } else {
        Rejection::InvalidScenario {
            reason: format!("surface: {error}"),
        }
    }
}
impl Runtime {
    pub fn new(plan: &Plan, flights: &BTreeMap<String, Flight>) -> Result<Self, Rejection> {
        let build = || -> anyhow::Result<Self> {
            anyhow::ensure!(
                plan.flights.len() == flights.len(),
                "surface flight count mismatch"
            );
            if let Some(c) = &plan.following {
                anyhow::ensure!(
                    (1.0..=100.0).contains(&c.gap_m)
                        && (0.1..=20.0).contains(&c.speed_limit_mps)
                        && (0.01..=5.0).contains(&c.acceleration_mps2)
                        && (0.01..=5.0).contains(&c.braking_mps2),
                    "invalid following configuration"
                );
                anyhow::ensure!(
                    flights
                        .values()
                        .all(|f| f.plan().kind != crate::operations::FlightKind::Return),
                    "rolling taxi supports independent departures and arrivals, not return flights"
                );
            }
            let mut tracker = Tracker::new(plan.sections.clone())?;
            for (id, flight) in flights {
                let paths = plan
                    .flights
                    .get(id)
                    .ok_or_else(|| anyhow::anyhow!("missing surface flight {id}"))?;
                let d = &flight.plan().durations;
                for (route, durations) in [
                    (&paths.departure, [d.pushback, d.taxi_out]),
                    (&paths.arrival, [d.runway_exit, d.taxi_in]),
                ] {
                    anyhow::ensure!(
                        route.anchors.is_empty()
                            || (route.anchors.len() == 3
                                && route.anchors.iter().all(|p| p.latitude_deg.is_finite()
                                    && p.longitude_deg.is_finite()
                                    && p.latitude_deg.abs() <= 90.0
                                    && p.longitude_deg.abs() <= 180.0)),
                        "invalid route anchors"
                    );
                    anyhow::ensure!(route.stages.len() == 2, "expected two surface stages");
                    let mut previous = 0.0;
                    for (samples, duration) in route.stages.iter().zip(durations) {
                        anyhow::ensure!(
                            duration <= 10_000
                                && samples.len() as u64 == duration + 1
                                && samples.first() == Some(&previous),
                            "surface timing mismatch"
                        );
                        for &distance in samples {
                            anyhow::ensure!(
                                distance.is_finite() && distance >= previous,
                                "invalid surface progress"
                            );
                            previous = distance;
                        }
                    }
                    anyhow::ensure!(previous > 0.0, "empty surface movement");
                    let mut coverage: Vec<_> =
                        route.spans.iter().map(|(_, a, b)| (*a, *b)).collect();
                    coverage.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let mut covered = 0.0_f64;
                    for (start, end) in coverage {
                        anyhow::ensure!(start <= covered + 0.000001, "gap in surface coverage");
                        covered = covered.max(end);
                    }
                    anyhow::ensure!(covered >= previous, "surface route ends before movement");
                    // Validate arrival too, before any actions run.
                    let mut check = Tracker::new(plan.sections.clone())?;
                    check.add_spans(id, route.spans.clone(), plan.dimensions, plan.margin_m)?;
                }
                if flight.phase() != Phase::Scheduled {
                    tracker.add_spans(
                        id,
                        paths.departure.spans.clone(),
                        plan.dimensions,
                        plan.margin_m,
                    )?;
                }
            }
            Ok(Self {
                plan: Arc::new(plan.clone()),
                tracker,
                tick: 0,
            })
        };
        build().map_err(rejection)
    }
    pub fn following(&self) -> bool {
        self.plan.following.is_some()
    }
    pub fn clearance_sections(
        &self,
        id: &str,
        permission: Permission,
    ) -> std::collections::BTreeSet<String> {
        if let Some(c) = &self.plan.following {
            let (route, start, end) = match permission {
                Permission::TaxiOut => {
                    let route = &self.plan.flights[id].departure;
                    (route, route.stages[1][0], route.stages[1][0] + c.gap_m)
                }
                Permission::Land | Permission::TaxiIn => {
                    let route = &self.plan.flights[id].arrival;
                    (route, 0.0, self.arrival_exit_reservation(id))
                }
                _ => return self.plan.required_sections(id, permission),
            };
            return surface::covered_sections(
                &route.spans,
                start,
                end,
                self.plan.dimensions.length_m / 2.0 + self.plan.margin_m,
            );
        }
        self.plan.required_sections(id, permission)
    }
    fn taxi_route(&self, id: &str, phase: Phase) -> &Route {
        if phase == Phase::TaxiingOut {
            &self.plan.flights[id].departure
        } else {
            &self.plan.flights[id].arrival
        }
    }
    pub fn initial_motion(&self, id: &str, phase: Phase) -> Option<TaxiMotion> {
        self.plan.following.as_ref().map(|_| TaxiMotion {
            progress_m: if phase == Phase::TaxiingOut {
                self.plan.flights[id].departure.stages[1][0]
            } else {
                0.0
            },
            speed_mps: 0.0,
        })
    }
    pub fn taxi_end(&self, id: &str, phase: Phase) -> f64 {
        *self.taxi_route(id, phase).stages[1].last().unwrap()
    }
    pub fn exit_end(&self, id: &str) -> f64 {
        *self.plan.flights[id].arrival.stages[0].last().unwrap()
    }
    fn arrival_exit_reservation(&self, id: &str) -> f64 {
        match &self.plan.following {
            Some(c) => self.exit_end(id) + c.gap_m,
            None => *self.plan.flights[id].arrival.stages[1].last().unwrap(),
        }
    }
    // Use the same limiting section and braking calculation for motion and
    // diagnostics. A distant reservation alone does not establish a wait.
    fn next_motion(
        &self,
        id: &str,
        phase: Phase,
        previous: &TaxiMotion,
        claims: [&BTreeMap<String, surface::Claim>; 2],
    ) -> Result<(f64, f64, Option<crate::surface_traffic::Wait>), Rejection> {
        let c = self.plan.following.as_ref().expect("rolling motion");
        let half = self.plan.dimensions.length_m / 2.0 + self.plan.margin_m;
        let mut limit = self.taxi_end(id, phase);
        let mut blocker = None;
        for (section, start, end) in &self.taxi_route(id, phase).spans {
            let bound = start - half - c.gap_m - 1e-6;
            if *end < previous.progress_m - half || bound >= limit {
                continue;
            }
            if let Some(owner) = claims
                .iter()
                .filter_map(|m| m.get(section)?.reserved_by.as_deref())
                .find(|owner| *owner != id)
            {
                limit = bound;
                blocker = Some((section, owner));
            }
        }
        let (distance, speed) = crate::taxi_following::braking_step(
            previous.speed_mps,
            (limit - previous.progress_m).max(0.0),
            1.0,
            c.speed_limit_mps,
            c.acceleration_mps2,
            c.braking_mps2,
            false,
        )
        .map_err(rejection)?;
        let wait = if speed == 0.0 && previous.speed_mps == 0.0 && distance == 0.0 {
            blocker.map(|(section, owner)| crate::surface_traffic::Wait {
                flight_id: id.into(),
                section: section.clone(),
                owner: owner.into(),
            })
        } else {
            None
        };
        Ok((distance, speed, wait))
    }

    pub(crate) fn deadlock(&self, flights: &BTreeMap<String, Flight>) -> Option<TaxiDeadlock> {
        self.plan.following.as_ref()?;
        let stopped = flights.iter().filter(|(_, f)| {
            matches!(
                f.phase(),
                Phase::TaxiingOut | Phase::ExitingRunway | Phase::TaxiingIn
            ) && f.taxi_motion().is_some_and(|m| m.speed_mps == 0.0)
        });
        if stopped.clone().take(2).count() < 2 {
            return None;
        }
        let claims = self.claims();
        let mut waits = vec![];
        for (id, f) in stopped {
            let (_, _, wait) = self
                .next_motion(id, f.phase(), f.taxi_motion()?, [&claims, &claims])
                .ok()?;
            if let Some(w) = wait {
                waits.push(w);
            }
        }
        let cycles = crate::surface_traffic::circular_waits(&waits);
        if cycles.is_empty() {
            return None;
        }
        waits.retain(|w| cycles.iter().any(|c| c.contains(&w.flight_id)));
        Some(TaxiDeadlock { cycles, waits })
    }
    /// Claim both current and braking footprints. Old claims prevent relying on
    /// another aircraft's predicted movement; new claims arbitrate merges.
    pub fn step_taxi(
        &mut self,
        flights: &BTreeMap<String, Flight>,
    ) -> Result<BTreeMap<String, TaxiMotion>, Rejection> {
        let c = self.plan.following.as_ref().expect("following enabled");
        let old = self.claims();
        let mut order: Vec<_> = flights
            .iter()
            .filter(|(_, f)| {
                matches!(
                    f.phase(),
                    Phase::TaxiingOut | Phase::ExitingRunway | Phase::TaxiingIn
                )
            })
            .map(|(id, f)| (id.clone(), f.taxi_motion().unwrap().clone()))
            .collect();
        order.sort_by(|(a, x), (b, y)| {
            (self.taxi_end(a, flights[a].phase()) - x.progress_m)
                .total_cmp(&(self.taxi_end(b, flights[b].phase()) - y.progress_m))
                .then(a.cmp(b))
        });
        let mut result = BTreeMap::new();
        for (id, previous) in order {
            let current = self.claims();
            let phase = flights[&id].phase();
            let (distance, speed, _) = self.next_motion(&id, phase, &previous, [&old, &current])?;
            let progress = previous.progress_m + distance;
            let mut reserved = (progress + speed * speed / (2.0 * c.braking_mps2) + c.gap_m)
                .min(self.taxi_end(&id, phase) + c.gap_m);
            if phase == Phase::ExitingRunway {
                // Keep the pre-reserved exit corridor until physically vacated.
                reserved = reserved.max(self.arrival_exit_reservation(&id));
            }
            self.tracker.reserve_to(&id, reserved).map_err(rejection)?;
            self.tracker.advance(&id, progress).map_err(rejection)?;
            result.insert(
                id,
                TaxiMotion {
                    progress_m: progress,
                    speed_mps: speed,
                },
            );
        }
        Ok(result)
    }
    pub fn spawn(&mut self, id: &str) -> Result<(), Rejection> {
        self.tracker
            .add_spans(
                id,
                self.plan.flights[id].departure.spans.clone(),
                self.plan.dimensions,
                self.plan.margin_m,
            )
            .map_err(rejection)
    }
    pub fn traffic_summary(&self) -> serde_json::Value {
        self.tracker.traffic_summary()
    }
    pub fn claims(&self) -> BTreeMap<String, surface::Claim> {
        self.tracker.claims()
    }
    pub fn clear(&mut self, id: &str, permission: Permission) -> Result<(), Rejection> {
        let paths = &self.plan.flights[id];
        let result = match permission {
            Permission::Pushback => self
                .tracker
                .reserve_to(id, *paths.departure.stages[0].last().unwrap()),
            Permission::TaxiOut => self.tracker.reserve_to(
                id,
                if let Some(c) = &self.plan.following {
                    paths.departure.stages[1][0] + c.gap_m
                } else {
                    *paths.departure.stages[1].last().unwrap()
                },
            ),
            Permission::Land => self.tracker.add_spans(
                id,
                paths.arrival.spans.clone(),
                self.plan.dimensions,
                self.plan.margin_m,
            ),
            // Rolling mode protects the exit corridor; taxi-in extends its braking
            // envelope as space becomes available. Legacy mode reserves to stand.
            Permission::TaxiIn => self
                .tracker
                .reserve_to(id, self.arrival_exit_reservation(id)),
            Permission::Takeoff | Permission::Hold => Ok(()),
        };
        result.map_err(rejection)
    }
    pub fn reserve_arrival_exit(&mut self, id: &str) -> Result<(), Rejection> {
        self.tracker
            .reserve_to(id, self.arrival_exit_reservation(id))
            .map_err(rejection)
    }
    pub fn advance(&mut self, id: &str, flight: &Flight, tick: u64) -> Result<(), Rejection> {
        let paths = &self.plan.flights[id];
        let samples = match flight.phase() {
            Phase::PushingBack => &paths.departure.stages[0],
            Phase::TaxiingOut | Phase::ExitingRunway | Phase::TaxiingIn if self.following() => {
                return Ok(())
            }
            Phase::TaxiingOut => &paths.departure.stages[1],
            Phase::ExitingRunway => &paths.arrival.stages[0],
            Phase::TaxiingIn => &paths.arrival.stages[1],
            _ => return Ok(()),
        };
        let elapsed = tick.saturating_sub(flight.phase_started_tick()) as usize;
        self.tracker
            .advance(id, samples[elapsed.min(samples.len() - 1)])
            .map_err(rejection)
    }
    pub fn parked(&mut self, id: &str, progress: f64) -> Result<(), Rejection> {
        // Retain the parked footprint, but release unused forward braking space.
        self.tracker.reserve_to(id, progress).map_err(rejection)
    }
    pub fn departed(&mut self, id: &str) -> Result<(), Rejection> {
        // Handoff only after the entire takeoff stage, well beyond the ground
        // route endpoint. No ground position is changed by this bookkeeping.
        let route = &self.plan.flights[id].departure;
        let end = route
            .spans
            .iter()
            .map(|(_, _, end)| *end)
            .fold(0.0, f64::max)
            + self.plan.dimensions.length_m / 2.0
            + self.plan.margin_m
            + 1.0;
        self.tracker.reserve_to(id, end).map_err(rejection)?;
        self.tracker.advance(id, end).map_err(rejection)?;
        self.tracker.finish(id).map_err(rejection)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TaxiDeadlock {
    pub cycles: Vec<Vec<String>>,
    pub waits: Vec<crate::surface_traffic::Wait>,
}
