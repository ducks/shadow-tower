//! Geographic route adapters for the resource-coordination model.
use crate::{
    airport_package::Package,
    departure,
    domain::{Aircraft, Observation},
    landing,
};
use serde::Deserialize;
use shadow_tower::{
    air_route::AirRouteSpec,
    ground::{GroundRoute, GroundRouteSpec},
    operations::{Durations, Flight, FlightPlan, Phase, Scenario},
};
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub version: u8,
    #[serde(default)]
    pub procedures: Option<String>,
    pub horizon: u64,
    pub seconds_per_frame: u64,
    pub frame_ms: u64,
    #[serde(default)]
    pub surface: Option<crate::mapped_surface::Config>,
    flights: Vec<Assignment>,
    stands: BTreeMap<String, StandFiles>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    #[serde(default)]
    arrival_profile: Option<String>,
    #[serde(default)]
    spawn_on_release: bool,
    id: String,
    origin: String,
    destination: String,
    release_tick: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StandFiles {
    departure: String,
    arrival: Option<String>,
}
#[derive(Clone)]
pub(crate) struct Track {
    pub(crate) frames: Vec<Observation>,
}
impl Track {
    fn duration(&self) -> u64 {
        (self.frames.len() - 1) as u64
    }
    fn at(&self, elapsed: u64) -> Observation {
        self.frames[elapsed.min(self.duration()) as usize].clone()
    }
}
pub struct Geometry {
    pub package: Package,
    pub config: Config,
    pub scenario: Scenario,
    tracks: BTreeMap<String, Vec<Track>>,
    departures: BTreeMap<String, shadow_tower::procedure_flight::Trajectory>,
}
fn ground(spec: GroundRouteSpec, elevation: f64) -> anyhow::Result<Track> {
    let route = GroundRoute::from_spec(spec).map_err(|e| anyhow::anyhow!("route: {e:?}"))?;
    anyhow::ensure!(route.duration_seconds() < 10000., "ground route too long");
    let frames = (0..=route.duration_seconds().ceil() as u64)
        .map(|t| {
            let s = route.sample(t as f64).unwrap();
            observation(
                s.position.latitude_deg,
                s.position.longitude_deg,
                elevation,
                s.heading_true_deg,
                s.speed_mps,
                true,
            )
        })
        .collect();
    Ok(Track { frames })
}
fn observation(
    lat: f64,
    lon: f64,
    alt: f64,
    heading: f64,
    speed: f64,
    ground: bool,
) -> Observation {
    Observation {
        icao24: String::new(),
        callsign: String::new(),
        latitude: lat,
        longitude: lon,
        altitude_m: Some(alt),
        heading_deg: Some(heading),
        velocity_ms: Some(speed),
        vertical_rate_ms: Some(0.),
        on_ground: Some(ground),
        callsign_reported: true,
        observed_at: 0,
        source: "simulation".into(),
    }
}
fn separation(a: &Observation, b: &Observation) -> f64 {
    let north = (a.latitude - b.latitude) * 111195.;
    let east = (a.longitude - b.longitude) * 111195. * a.latitude.to_radians().cos();
    north
        .hypot(east)
        .hypot(a.altitude_m.unwrap_or(0.) - b.altitude_m.unwrap_or(0.))
}
impl Geometry {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let config: Config = serde_json::from_slice(&std::fs::read(path)?)?;
        anyhow::ensure!(
            config.version == 1
                && (1..=16).contains(&config.flights.len())
                && config.horizon <= 10000
                && (1..=15).contains(&config.seconds_per_frame)
                && (50..=2000).contains(&config.frame_ms),
            "invalid mapped scenario bounds"
        );
        let root = path.parent().unwrap_or(Path::new("."));
        let package = Package::from_env()?;
        let procedures = config
            .procedures
            .as_ref()
            .map(
                |file| -> anyhow::Result<shadow_tower::procedures::Context> {
                    shadow_tower::procedures::Context::load(
                        &path.parent().unwrap_or(Path::new(".")).join(file),
                    )
                },
            )
            .transpose()?;
        if let Some(context) = &procedures {
            anyhow::ensure!(
                context.catalog.airport_id == package.airport.icao,
                "procedure airport mismatch"
            );
        }
        let elevation = package.manifest.elevation_m;
        let air: AirRouteSpec = package.circuit.clone();
        let duration = air.duration_seconds()?.ceil() as u64;
        anyhow::ensure!(duration <= 10000, "circuit too long");
        let circuit = Track {
            frames: (0..=duration)
                .map(|t| {
                    let s = air.sample(t as f64).unwrap();
                    observation(
                        s.latitude_deg,
                        s.longitude_deg,
                        s.altitude_m_msl,
                        s.heading_true_deg,
                        s.speed_mps,
                        false,
                    )
                })
                .collect(),
        };
        let mut plan = landing::Plan::for_route(&air, &package.runway, &package.manifest)?;
        let exit_start = package.arrival_taxi.exit.waypoints[0];
        plan.stop = landing::Point {
            latitude_deg: exit_start.latitude_deg,
            longitude_deg: exit_start.longitude_deg,
            altitude_m_msl: elevation,
        };
        let mut landing_frames = vec![];
        for t in 0..=10000 {
            let frame = plan.frame(departure::frame(&package.runway, 0), t, 0, 1)?;
            let complete = frame.phase == "landing complete";
            landing_frames.push(frame.observation);
            if complete {
                break;
            }
        }
        anyhow::ensure!(landing_frames.len() < 10001, "landing too long");
        let landing = Track {
            frames: landing_frames,
        };
        let mut tracks = BTreeMap::new();
        let mut departures = BTreeMap::new();
        let mut flights = vec![];
        for f in &config.flights {
            let intent = procedures.as_ref().and_then(|p| p.flight_routes.get(&f.id));
            let profile = intent.and_then(|i| i.departure_profile.as_ref());
            let inbound_profile: Option<shadow_tower::arrival_flight::Profile> = f
                .arrival_profile
                .as_ref()
                .map(|file| -> anyhow::Result<_> {
                    Ok(serde_json::from_slice(&std::fs::read(root.join(file))?)?)
                })
                .transpose()?;
            if let Some(inbound) = &inbound_profile {
                inbound.validate()?;
                anyhow::ensure!(
                    profile.is_none(),
                    "arrival cannot have a departure execution profile"
                );
            }
            let from = config
                .stands
                .get(&f.origin)
                .ok_or_else(|| anyhow::anyhow!("missing origin"))?;
            let to = config
                .stands
                .get(&f.destination)
                .ok_or_else(|| anyhow::anyhow!("missing destination"))?;
            let dep: serde_json::Value =
                serde_json::from_slice(&std::fs::read(root.join(&from.departure))?)?;
            let arrival: crate::arrival_taxi::Plan = serde_json::from_slice(&std::fs::read(
                root.join(to.arrival.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("destination stand has no mapped arrival route")
                })?),
            )?)?;
            arrival.validate()?;
            anyhow::ensure!(
                arrival.stand == f.destination && arrival.runway == package.manifest.radio.runway,
                "arrival identity mismatch"
            );
            let pushback = ground(serde_json::from_value(dep["pushback"].clone())?, elevation)?;
            let taxi = ground(serde_json::from_value(dep["approach"].clone())?, elevation)?;
            let mut takeoff = ground(serde_json::from_value(dep["lineup"].clone())?, elevation)?;
            let mut origin = package.runway.clone();
            origin.a_lat = takeoff.frames.last().unwrap().latitude;
            origin.a_lon = takeoff.frames.last().unwrap().longitude;
            let first = departure::frame(&origin, 0).observation;
            anyhow::ensure!(
                separation(takeoff.frames.last().unwrap(), &first) < 1.,
                "lineup disconnected from takeoff"
            );
            let takeoff_end = if profile.is_some() {
                60
            } else {
                departure::FINISH_SECONDS
            };
            takeoff.frames.extend((1..=takeoff_end).map(|t| {
                let mut frame = departure::frame(&origin, t).observation;
                if let Some(profile) = profile {
                    if t >= 35 {
                        frame.altitude_m =
                            Some(elevation + (t - 35) as f64 * profile.initial_climb_rate_mps);
                        frame.vertical_rate_ms = Some(profile.initial_climb_rate_mps);
                    }
                }
                frame
            }));
            let airborne = if let Some(profile) = profile {
                let branch = procedures
                    .as_ref()
                    .unwrap()
                    .catalog
                    .branch(&intent.unwrap().departure)?;
                let start = takeoff.frames.last().unwrap();
                let trajectory = shadow_tower::procedure_flight::Trajectory::compile(
                    branch,
                    shadow_tower::ground::Position {
                        latitude_deg: start.latitude,
                        longitude_deg: start.longitude,
                    },
                    start.altitude_m.unwrap(),
                    profile,
                )?;
                let frames = (0..=trajectory.duration_seconds().ceil() as u64)
                    .map(|t| {
                        let sample = trajectory.sample(t as f64).unwrap();
                        let mut pose = observation(
                            sample.position.latitude_deg,
                            sample.position.longitude_deg,
                            sample.altitude_m_msl,
                            sample.heading_true_deg,
                            profile.speed_mps,
                            false,
                        );
                        pose.vertical_rate_ms = Some(sample.vertical_rate_mps);
                        pose
                    })
                    .collect();
                departures.insert(f.id.clone(), trajectory);
                Track { frames }
            } else {
                circuit.clone()
            };
            let exit = ground(arrival.exit, elevation)?;
            let taxi_in = ground(arrival.taxi, elevation)?;
            let mut stages = vec![
                pushback,
                taxi,
                takeoff,
                airborne,
                landing.clone(),
                exit,
                taxi_in,
            ];
            if let Some(inbound) = &inbound_profile {
                stages[3] = Track {
                    frames: (0..=inbound.inbound_seconds)
                        .map(|tick| {
                            let p = inbound.inbound(tick as f64);
                            observation(
                                p.latitude_deg,
                                p.longitude_deg,
                                inbound.altitude_m_msl,
                                p.heading_deg,
                                inbound.speed_mps,
                                false,
                            )
                        })
                        .collect(),
                };
                let mut arrival_plan = plan.clone();
                arrival_plan.entry = landing::Point {
                    latitude_deg: inbound.entry_latitude_deg,
                    longitude_deg: inbound.entry_longitude_deg,
                    altitude_m_msl: inbound.altitude_m_msl,
                };
                arrival_plan.entry_speed_mps = inbound.speed_mps;
                arrival_plan.entry_vertical_rate_mps = 0.0;
                let heading = ((arrival_plan.touchdown.longitude_deg
                    - arrival_plan.entry.longitude_deg)
                    * ((arrival_plan.touchdown.latitude_deg + arrival_plan.entry.latitude_deg)
                        / 2.0)
                        .to_radians()
                        .cos())
                .atan2(arrival_plan.touchdown.latitude_deg - arrival_plan.entry.latitude_deg)
                .to_degrees()
                .rem_euclid(360.0);
                anyhow::ensure!(
                    ((heading - inbound.inbound_heading_deg + 180.0).rem_euclid(360.0) - 180.0)
                        .abs()
                        < 1.0,
                    "arrival entry heading must align with final approach"
                );
                stages[4].frames.clear();
                for tick in 0..=10000 {
                    let frame =
                        arrival_plan.frame(departure::frame(&package.runway, 0), tick, 0, 1)?;
                    let done = frame.phase == "landing complete";
                    stages[4].frames.push(frame.observation);
                    if done {
                        break;
                    }
                }
                anyhow::ensure!(stages[4].duration() < 10000, "arrival landing too long");
            }
            for (stage, pair) in stages.windows(2).enumerate() {
                if inbound_profile.is_some() && stage < 3 {
                    continue;
                }
                if profile.is_some() && stage >= 3 {
                    break;
                }
                anyhow::ensure!(
                    separation(pair[0].frames.last().unwrap(), &pair[1].frames[0]) < 1.,
                    "disconnected phases for {} at stage {}: {}m",
                    f.id,
                    stage,
                    separation(pair[0].frames.last().unwrap(), &pair[1].frames[0])
                );
            }
            let d: Vec<_> = stages.iter().map(Track::duration).collect();
            flights.push(FlightPlan {
                arrival_profile: inbound_profile.clone(),
                spawn_on_release: f.spawn_on_release,
                kind: if inbound_profile.is_some() {
                    shadow_tower::operations::FlightKind::Arrival
                } else if profile.is_some() {
                    shadow_tower::operations::FlightKind::Departure
                } else {
                    shadow_tower::operations::FlightKind::Return
                },
                id: f.id.clone(),
                origin_stand: f.origin.clone(),
                destination_stand: f.destination.clone(),
                release_tick: f.release_tick,
                durations: Durations {
                    pushback: d[0],
                    taxi_out: d[1],
                    takeoff: d[2],
                    circuit: d[3],
                    landing: d[4],
                    runway_exit: d[5],
                    taxi_in: d[6],
                },
            });
            tracks.insert(f.id.clone(), stages);
        }
        // Every destination must be the same physical endpoint as that stand's origin.
        for a in &flights {
            for b in &flights {
                if a.destination_stand == b.origin_stand {
                    anyhow::ensure!(
                        separation(
                            tracks[&a.id][6].frames.last().unwrap(),
                            &tracks[&b.id][0].frames[0]
                        ) < 1.,
                        "stand endpoints disagree"
                    );
                }
            }
        }
        let surface = config
            .surface
            .as_ref()
            .map(|s| s.build(&tracks))
            .transpose()?;
        let scenario = Scenario {
            procedures,
            version: if surface.is_some() { 2 } else { 1 },
            surface,
            runway: package.manifest.radio.runway.clone(),
            stands: config.stands.keys().cloned().collect(),
            flights,
        };
        shadow_tower::operations::State::from_scenario(&scenario)
            .map_err(|e| anyhow::anyhow!("scenario: {e:?}"))?;
        Ok(Self {
            package,
            config,
            scenario,
            tracks,
            departures,
        })
    }
    pub fn arrival_overlays(&self) -> Vec<serde_json::Value> {
        let mut routes = Vec::new();
        for f in &self.scenario.flights {
            if let Some(p) = &f.arrival_profile {
                let point = |s: shadow_tower::arrival_flight::Sample| serde_json::json!({"latitude_deg":s.latitude_deg,"longitude_deg":s.longitude_deg});
                routes.push(serde_json::json!({"flight_id":f.id,"label":format!("{} INBOUND",f.id),"label_at_start":true,"points":[point(p.inbound(0.0)),point(p.inbound(p.inbound_seconds as f64))]}));
                routes.push(serde_json::json!({"flight_id":f.id,"label":format!("{} HOLD / APPROACH ENTRY",f.id),"points":(0..=120).map(|i|point(p.holding(i as f64*p.holding_seconds as f64/120.0))).collect::<Vec<_>>()}));
                routes.push(serde_json::json!({"flight_id":f.id,"label":format!("{} FINAL / ROLLOUT",f.id),"points":self.tracks[&f.id][4].frames.iter().step_by(3).map(|o|serde_json::json!({"latitude_deg":o.latitude,"longitude_deg":o.longitude})).collect::<Vec<_>>()}));
            }
        }
        routes
    }
    pub fn departure_overlays(&self) -> Vec<serde_json::Value> {
        self.departures.iter().map(|(id, trajectory)| {
            let intent=&self.scenario.procedures.as_ref().unwrap().flight_routes[id];
            serde_json::json!({"flight_id":id,"branch_id":intent.departure,"handoff_nm":intent.departure_profile.as_ref().unwrap().handoff_distance_nm,"points":trajectory.local_path()})
        }).collect()
    }
    fn stage(f: &Flight, tick: u64) -> (usize, u64, bool) {
        let elapsed = tick.saturating_sub(f.phase_started_tick());
        match f.phase() {
            Phase::Scheduled | Phase::AtStand => (0, 0, false),
            Phase::PushingBack => (0, elapsed, true),
            Phase::AwaitingTaxi => (0, u64::MAX, false),
            Phase::TaxiingOut => (1, elapsed, true),
            Phase::HoldingShort => (1, u64::MAX, false),
            Phase::TakingOff => (2, elapsed, true),
            Phase::Inbound
            | Phase::Holding
            | Phase::ApproachCleared
            | Phase::Circuit
            | Phase::Departing => (3, elapsed, true),
            Phase::Departed => (3, u64::MAX, false),
            Phase::AwaitingLanding => (3, u64::MAX, false),
            Phase::Landing => (4, elapsed, true),
            Phase::AwaitingTaxiIn => (4, u64::MAX, false),
            Phase::ExitingRunway => (5, elapsed, true),
            Phase::TaxiingIn => (6, elapsed, true),
            Phase::Parked => (6, u64::MAX, false),
        }
    }
    /// Actual mapped pose and ground-edge membership, never inferred from route intent.
    pub fn traffic(
        &self,
        id: &str,
        flight: &Flight,
        tick: u64,
        graph: &shadow_tower::operations_graph::Graph,
    ) -> serde_json::Value {
        use shadow_tower::operations::{Permission, Phase};
        use shadow_tower::operations_graph::movement_id;
        if flight.phase() == Phase::Scheduled {
            return serde_json::json!({"flight_id":id,"origin_stand":if flight.plan().arrival_profile.is_some() {None} else {Some(&flight.plan().origin_stand)},"destination_stand":flight.plan().destination_stand,
                "tick":tick,"phase":flight.phase(),"tracking_status":"scheduled","pose":null,
                "release_tick":flight.plan().release_tick,"moving":false});
        }
        let aircraft = self.aircraft(id, flight, tick);
        let (stage, time, moving) = Self::stage(flight, tick);
        let moving = flight.taxi_motion().map_or(moving, |m| m.speed_mps > 0.0);
        let permission = match flight.phase() {
            Phase::PushingBack => Some(Permission::Pushback),
            Phase::TaxiingOut => Some(Permission::TaxiOut),
            Phase::TakingOff => Some(Permission::Takeoff),
            Phase::Landing => Some(Permission::Land),
            Phase::ExitingRunway | Phase::TaxiingIn => Some(Permission::TaxiIn),
            _ => None,
        };
        let movement = permission.map(|p| movement_id(id, p));
        let edge = match flight.phase() {
            Phase::PushingBack | Phase::TaxiingOut | Phase::ExitingRunway => movement
                .as_ref()
                .map(|m| shadow_tower::navigation_graph::movement_edge(m, 0)),
            Phase::TaxiingIn => movement
                .as_ref()
                .map(|m| shadow_tower::navigation_graph::movement_edge(m, 1)),
            _ => None,
        };
        let at_node = match flight.phase() {
            Phase::AtStand => Some(format!("stand/{}", flight.plan().origin_stand)),
            Phase::Parked => Some(format!("stand/{}", flight.plan().destination_stand)),
            Phase::AwaitingTaxi => graph.movements[&movement_id(id, Permission::Pushback)]
                .path
                .last()
                .cloned(),
            Phase::HoldingShort => graph.movements[&movement_id(id, Permission::TaxiOut)]
                .path
                .last()
                .cloned(),
            _ => None,
        };
        let track = &self.tracks[id][stage];
        let elapsed = time.min(track.duration());
        let active_published = if flight.phase() == Phase::Departing {
            self.departures
                .get(id)
                .map(|t| t.sample(elapsed as f64).expect("bounded trajectory time"))
        } else {
            None
        };
        let handoff = if flight.phase() == Phase::Departed {
            self.departures
                .get(id)
                .map(|t| t.sample(t.duration_seconds()).unwrap())
        } else {
            None
        };
        serde_json::json!({
            "flight_id":id,"origin_stand":if flight.plan().arrival_profile.is_some() {None} else {Some(&flight.plan().origin_stand)},"destination_stand":flight.plan().destination_stand,"tick":tick,"phase":flight.phase(),"tracking_status":if flight.phase() == Phase::Departed {"handed_off_last_known_pose"} else {"tracked"},"pose":aircraft.observation,
            "taxi_motion":flight.taxi_motion(),"active_movement":movement,"ground_edge":edge,"at_node":at_node,
            "arrival_profile":flight.plan().arrival_profile,
            "airborne_edge":match flight.phase() {
                Phase::Inbound => Some(format!("inbound/{id}")),
                Phase::Holding | Phase::ApproachCleared => Some(shadow_tower::navigation_graph::movement_edge(&movement_id(id,Permission::Hold),0)),
                Phase::Landing => Some(shadow_tower::navigation_graph::movement_edge(&movement_id(id,Permission::Land),0)),
                _ => None
            },
            "holding_elapsed_seconds":if matches!(flight.phase(),Phase::Holding | Phase::ApproachCleared) {Some(Self::holding_elapsed(flight,tick))} else {None},
            "trajectory_stage":if matches!(flight.phase(), Phase::Inbound) {"synthetic_inbound"}
                else if matches!(flight.phase(), Phase::Holding | Phase::ApproachCleared) {"synthetic_holding"}
                else if matches!(flight.phase(), Phase::Departing | Phase::Departed) { "published_departure" } else { ["pushback","taxi_out","mapped_takeoff","fictional_circuit","mapped_landing","runway_exit","taxi_in"][stage] },
            "stage_elapsed_seconds":if matches!(flight.phase(),Phase::Holding | Phase::ApproachCleared) {Self::holding_elapsed(flight,tick) as u64} else if flight.taxi_motion().is_some() {tick.saturating_sub(flight.phase_started_tick())} else {elapsed},"stage_duration_seconds":if flight.taxi_motion().is_some() {None} else if matches!(flight.phase(),Phase::Holding | Phase::ApproachCleared) {Some(flight.plan().arrival_profile.as_ref().unwrap().holding_seconds)} else {Some(track.duration())},"moving":moving,
            "published_intent":graph.flight_routes.get(id),"active_published_edge":active_published.as_ref().map(|p|&p.edge_id),"edge_fraction":active_published.as_ref().map(|p|p.edge_fraction),"bank_deg":if matches!(flight.phase(),Phase::Holding | Phase::ApproachCleared) {flight.plan().arrival_profile.as_ref().map(|p|p.bank_deg())} else {active_published.as_ref().map(|p|p.bank_deg)},"transitioning_to":active_published.as_ref().and_then(|p|p.transitioning_to.as_ref()),"handoff":handoff.map(|p|serde_json::json!({"edge_id":p.edge_id,"edge_fraction":p.edge_fraction,"transitioning_to":p.transitioning_to,"bank_deg":p.bank_deg,"remaining_route_retained":true}))
        })
    }
    fn holding_elapsed(f: &Flight, tick: u64) -> f64 {
        let elapsed = tick.saturating_sub(f.phase_started_tick());
        if f.phase() == Phase::ApproachCleared {
            let period = f.plan().arrival_profile.as_ref().unwrap().holding_seconds;
            (elapsed + period - (f.due_tick().unwrap() - f.phase_started_tick())) as f64
        } else {
            elapsed as f64
        }
    }
    pub fn aircraft(&self, id: &str, f: &Flight, tick: u64) -> Aircraft {
        let tracks = &self.tracks[id];
        let (stage, time, moving) = Self::stage(f, tick);
        let mut observation = tracks[stage].at(time);
        if matches!(stage, 1 | 5 | 6) {
            if let Some(motion) = f.taxi_motion() {
                let paths = &self.scenario.surface.as_ref().unwrap().flights[id];
                let samples = if stage == 1 {
                    &paths.departure.stages[1]
                } else {
                    &paths.arrival.stages[stage - 5]
                };
                let upper = samples
                    .partition_point(|p| *p <= motion.progress_m)
                    .min(samples.len() - 1);
                let lower = upper.saturating_sub(1);
                let fraction = if samples[upper] > samples[lower] {
                    ((motion.progress_m - samples[lower]) / (samples[upper] - samples[lower]))
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let a = &tracks[stage].frames[lower];
                let b = &tracks[stage].frames[upper];
                observation = a.clone();
                observation.latitude = a.latitude + (b.latitude - a.latitude) * fraction;
                observation.longitude = a.longitude + (b.longitude - a.longitude) * fraction;
                observation.heading_deg = a.heading_deg.zip(b.heading_deg).map(|(a, b)| {
                    (a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * fraction).rem_euclid(360.0)
                });
                observation.velocity_ms = Some(motion.speed_mps);
            }
        }
        if matches!(f.phase(), Phase::Holding | Phase::ApproachCleared) {
            let profile = f.plan().arrival_profile.as_ref().unwrap();
            let elapsed = Self::holding_elapsed(f, tick);
            let p = profile.holding(elapsed);
            observation = self::observation(
                p.latitude_deg,
                p.longitude_deg,
                profile.altitude_m_msl,
                p.heading_deg,
                profile.speed_mps,
                false,
            );
        }
        // Pushback route headings describe travel, opposite the aircraft nose.
        // Keep the same nose orientation while parked before pushback or awaiting taxi.
        if stage == 0 {
            observation.heading_deg = observation.heading_deg.map(|h| (h + 180.).rem_euclid(360.));
        }
        observation.icao24 = id.into();
        observation.callsign = id.into();
        observation.observed_at = if f.phase() == Phase::Departed {
            f.phase_started_tick()
        } else {
            tick
        };
        if !moving && f.phase() != Phase::Departed {
            observation.velocity_ms = Some(0.);
            observation.vertical_rate_ms = Some(0.);
        }
        let phase = serde_json::to_value(f.phase())
            .unwrap()
            .as_str()
            .unwrap()
            .replace('_', " ");
        Aircraft {
            observation,
            inferred_phase: phase,
            trail: vec![],
            schedule_match: None,
            assigned_heading_deg: None,
            assigned_altitude_ft: None,
            takeoff_cleared: stage >= 2,
            flight_id: Some(id.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shadow_sim_core::Simulation;
    use shadow_tower::operations::{Action, AirportModel, Permission, State};

    #[tokio::test]
    async fn two_arrivals_sequence_and_park_with_bounded_observations() {
        use shadow_tower::operations::{Attempt, EventKind};
        let geometry = Geometry::load(Path::new("config/kpdx-two-arrivals.json")).unwrap();
        let result = shadow_tower::operations_benchmark::run(
            geometry.scenario.clone(),
            10000,
            100,
            |input| async move {
                let index = input["clearance_checks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|c| c["allowed"] == true)
                    .unwrap();
                Ok(
                    serde_json::json!({"order":[index],"reason":"offline first available"})
                        .to_string(),
                )
            },
        )
        .await
        .unwrap();
        assert!(result.agent.complete, "{}", result.stop_reason);
        assert_eq!(result.agent.departed_flights, 6);
        assert_eq!(result.agent.parked_flights, 2);
        assert_eq!(result.agent.held_requests, 0);
        let final_state = result.agent_journal.replay().unwrap();
        assert_eq!(
            final_state.state().stand_owner("C12").unwrap(),
            Some("INBOUND_1")
        );
        assert_eq!(
            final_state.state().stand_owner("C14").unwrap(),
            Some("INBOUND_2")
        );
        assert_eq!(geometry.arrival_overlays().len(), 6);
        let mut sim = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        let mut arrival_runway_owner = None;
        let mut landings = 0;
        let mut both_holding = false;
        let mut arrival_blocks_arrival = false;
        for attempt in &result.agent_journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                let next = sim
                    .propose::<AirportModel>(record.tick, record.action.clone())
                    .unwrap()
                    .0;
                for id in ["INBOUND_1", "INBOUND_2"] {
                    let before = &sim.state().flights()[id];
                    let after = &next.state().flights()[id];
                    if before.phase() != Phase::Scheduled {
                        let a = geometry.aircraft(id, before, record.tick).observation;
                        let b = geometry.aircraft(id, after, record.tick).observation;
                        assert!(
                            separation(&a, &b) < 1.0,
                            "{id} teleported at {}",
                            record.tick
                        );
                    }
                }
                let a = &next.state().flights()["INBOUND_1"];
                let b = &next.state().flights()["INBOUND_2"];
                if a.phase() == Phase::Holding && b.phase() == Phase::Holding {
                    both_holding = true;
                    let pa = geometry.aircraft("INBOUND_1", a, record.tick).observation;
                    let pb = geometry.aircraft("INBOUND_2", b, record.tick).observation;
                    assert!(separation(&pa, &pb) > 1000.0, "configured holds overlap");
                }
                for e in &record.events {
                    if !e.flight_id.starts_with("INBOUND_") {
                        continue;
                    }
                    match &e.kind {
                        EventKind::ClearanceAccepted {
                            permission: Permission::Land,
                            ..
                        } => {
                            assert!(arrival_runway_owner.is_none());
                            arrival_runway_owner = Some(e.flight_id.clone());
                            landings += 1;
                        }
                        EventKind::ResourceReleased { resource } if resource == "runway/10L" => {
                            assert_eq!(arrival_runway_owner.as_deref(), Some(e.flight_id.as_str()));
                            arrival_runway_owner = None;
                        }
                        _ => {}
                    }
                }
                for id in ["INBOUND_1", "INBOUND_2"] {
                    if next.state().flights()[id].phase() == Phase::Holding {
                        let check =
                            next.state()
                                .assess_clearance(record.tick, id, Permission::Land);
                        arrival_blocks_arrival |= !check.allowed
                            && check
                                .blockers
                                .iter()
                                .any(|b| b.owner.starts_with("INBOUND_") && b.owner != id);
                    }
                }
                sim = next;
            }
        }
        assert!(both_holding && arrival_blocks_arrival);
        assert_eq!(landings, 2);
        assert!(arrival_runway_owner.is_none());
        eprintln!(
            "two arrivals: {} calls, final {}, max {} bytes",
            result.exchanges.len(),
            result.agent.final_tick,
            result
                .exchanges
                .iter()
                .map(|e| e.observation.to_string().len())
                .max()
                .unwrap()
        );
    }

    #[tokio::test]
    async fn mixed_arrival_controller_completes_with_bounded_observations() {
        let geometry = Geometry::load(Path::new("config/kpdx-mixed-traffic.json")).unwrap();
        let result = shadow_tower::operations_benchmark::run(
            geometry.scenario,
            10000,
            64,
            |input| async move {
                let index = input["clearance_checks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|c| c["allowed"] == true)
                    .unwrap();
                Ok(
                    serde_json::json!({"order":[index],"reason":"offline first available request"})
                        .to_string(),
                )
            },
        )
        .await
        .unwrap();
        assert!(result.agent.complete, "{}", result.stop_reason);
        assert_eq!(result.agent.departed_flights, 6);
        assert_eq!(result.agent.parked_flights, 1);
        assert_eq!(result.agent.held_requests, 0);
        assert!(result
            .exchanges
            .iter()
            .any(|e| e.observation["pending_requests"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["permission"] == "hold")));
        eprintln!(
            "mixed controller: {} calls, max {} bytes",
            result.exchanges.len(),
            result
                .exchanges
                .iter()
                .map(|e| e.observation.to_string().len())
                .max()
                .unwrap()
        );
    }

    #[test]
    fn mixed_arrival_holds_moves_and_parks_without_teleports() {
        use shadow_tower::operations::{Attempt, EventKind};
        let geometry = Geometry::load(Path::new("config/kpdx-mixed-traffic.json")).unwrap();
        let (finished, journal) =
            shadow_tower::operations::run_resource_aware(geometry.scenario.clone(), 10000).unwrap();
        assert!(
            finished.state().complete(),
            "unfinished: {:?}",
            finished
                .state()
                .flights()
                .iter()
                .map(|(id, f)| (id, f.phase()))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            finished.state().flights()["INBOUND_1"].phase(),
            Phase::Parked
        );
        assert_eq!(
            finished.state().stand_owner("C12").unwrap(),
            Some("INBOUND_1")
        );
        assert!(finished.state().runway_owner().is_none());
        assert_eq!(finished, journal.replay().unwrap());
        let mut sim = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        let mut hold_cycles = 0;
        let mut queued_approach = false;
        for attempt in &journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                let before = &sim.state().flights()["INBOUND_1"];
                let pose_before = geometry
                    .aircraft("INBOUND_1", before, record.tick)
                    .observation;
                let next = sim
                    .propose::<AirportModel>(record.tick, record.action.clone())
                    .unwrap()
                    .0;
                let after = &next.state().flights()["INBOUND_1"];
                if before.phase() != Phase::Scheduled {
                    let pose_after = geometry
                        .aircraft("INBOUND_1", after, record.tick)
                        .observation;
                    assert!(
                        separation(&pose_before, &pose_after) < 1.0,
                        "teleport at {} {:?}->{:?}",
                        record.tick,
                        before.phase(),
                        after.phase()
                    );
                }
                for event in &record.events {
                    if event.flight_id == "INBOUND_1" {
                        if matches!(
                            event.kind,
                            EventKind::PhaseChanged {
                                to: Phase::Holding,
                                ..
                            }
                        ) {
                            hold_cycles += 1;
                        }
                        if matches!(
                            event.kind,
                            EventKind::PhaseChanged {
                                to: Phase::ApproachCleared,
                                ..
                            }
                        ) {
                            queued_approach = true;
                        }
                    }
                }
                if after.phase() == Phase::Holding {
                    let a = geometry
                        .aircraft("INBOUND_1", after, record.tick)
                        .observation;
                    let b = geometry
                        .aircraft("INBOUND_1", after, record.tick + 1)
                        .observation;
                    assert!((79.0..81.0).contains(&separation(&a, &b)));
                    assert_eq!(a.on_ground, Some(false));
                    assert_ne!(next.state().runway_owner(), Some("INBOUND_1"));
                    assert!(next
                        .state()
                        .surface_claims()
                        .values()
                        .all(|c| c.occupied_by.as_deref() != Some("INBOUND_1")));
                }
                sim = next;
            }
        }
        assert!(
            hold_cycles >= 2,
            "expected a real wait through at least one loop"
        );
        assert!(queued_approach, "expected mid-loop landing clearance");
        eprintln!(
            "mixed traffic finished at {}, holding cycles {}",
            finished.tick(),
            hold_cycles
        );
    }

    #[tokio::test]
    async fn six_stand_graph_controller_observations_fit_and_complete() {
        let geometry =
            Geometry::load(Path::new("config/kpdx-multi-stand-departures.json")).unwrap();
        let result = shadow_tower::operations_benchmark::run(
            geometry.scenario,
            10000,
            32,
            |input| async move {
                assert!(serde_json::to_vec(&input).unwrap().len() <= 65536);
                for request in input["pending_requests"].as_array().unwrap() {
                    let id = request["flight_id"].as_str().unwrap();
                    assert_ne!(input["traffic"][id]["phase"], "scheduled");
                }
                let index = input["clearance_checks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|check| check["allowed"] == true)
                    .unwrap();
                Ok(
                    serde_json::json!({"order":[index],"reason":"offline first available request"})
                        .to_string(),
                )
            },
        )
        .await
        .unwrap();
        assert!(result.agent.complete, "{}", result.stop_reason);
        assert_eq!(result.agent.departed_flights, 6);
        assert_eq!(result.agent.accepted_clearances, 18);
        assert_eq!(result.agent.held_requests, 0);
        assert_eq!(result.exchanges.len(), 18);
        assert!(result.agent_journal.replay().unwrap().state().complete());
        eprintln!(
            "six-flight observations: max {} bytes",
            result
                .exchanges
                .iter()
                .map(|e| serde_json::to_vec(&e.observation).unwrap().len())
                .max()
                .unwrap()
        );
    }

    #[test]
    fn following_arrivals_roll_to_stands_and_replay() {
        use shadow_tower::operations::Attempt;
        let geometry = Geometry::load(Path::new("config/kpdx-following-arrivals.json")).unwrap();
        let (finished, journal) = shadow_tower::operations::run_resource_aware(
            geometry.scenario.clone(),
            geometry.config.horizon,
        )
        .unwrap();
        assert!(
            finished.state().complete(),
            "unfinished: {:?}",
            finished.state().flights()
        );
        let mut sim = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        let mut last = BTreeMap::<String, (u64, f64, f64, Observation)>::new();
        let mut arrivals = std::collections::BTreeSet::new();
        let mut checked_jump = false;
        let mut overlapping = false;
        for attempt in &journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                sim = sim.replay::<AirportModel>(record).unwrap();
                let mut taxi = 0;
                for (id, f) in sim.state().flights() {
                    if !matches!(
                        f.phase(),
                        Phase::ExitingRunway | Phase::TaxiingIn | Phase::Parked
                    ) {
                        continue;
                    }
                    arrivals.insert(id.clone());
                    let m = f.taxi_motion().unwrap();
                    let route = &geometry.scenario.surface.as_ref().unwrap().flights[id].arrival;
                    assert!(m.progress_m <= *route.stages[1].last().unwrap());
                    if f.phase() == Phase::ExitingRunway {
                        assert!(m.progress_m < *route.stages[0].last().unwrap());
                        assert_eq!(sim.state().runway_owner(), Some(id.as_str()));
                    } else {
                        assert!(m.progress_m >= *route.stages[0].last().unwrap());
                        assert_ne!(sim.state().runway_owner(), Some(id.as_str()));
                    }
                    if f.phase() == Phase::Parked {
                        assert_eq!(m.speed_mps, 0.0);
                        assert!((m.progress_m - route.stages[1].last().unwrap()).abs() < 1e-6);
                        assert_eq!(
                            sim.state()
                                .stand_owner(&f.plan().destination_stand)
                                .unwrap(),
                            Some(id.as_str())
                        );
                    } else {
                        taxi += 1;
                    }
                    let pose = geometry.aircraft(id, f, sim.tick()).observation;
                    assert_eq!(pose.velocity_ms, Some(m.speed_mps));
                    let traffic = geometry.traffic(id, f, sim.tick(), sim.state().airport_graph());
                    assert_eq!(traffic["moving"], m.speed_mps > 0.0);
                    if let Some((tick, progress, speed, previous_pose)) = last.get(id) {
                        assert!(m.progress_m >= *progress);
                        if sim.tick() == tick + 1 {
                            assert!(m.speed_mps - speed <= 0.500001);
                            assert!(speed - m.speed_mps <= 1.000001);
                            assert!(separation(&pose, previous_pose) <= 7.1);
                        }
                        if m.progress_m == *progress {
                            assert_eq!(pose.latitude, previous_pose.latitude);
                            assert_eq!(pose.longitude, previous_pose.longitude);
                        }
                    }
                    last.insert(id.clone(), (sim.tick(), m.progress_m, m.speed_mps, pose));
                }
                overlapping |= taxi > 1;
                if taxi > 0 && !checked_jump {
                    let target = sim.tick() + 200;
                    let jumped = sim
                        .propose::<AirportModel>(target, Action::Advance)
                        .unwrap()
                        .0;
                    let mut stepped = sim.clone();
                    for tick in sim.tick() + 1..=target {
                        stepped = stepped
                            .propose::<AirportModel>(tick, Action::Advance)
                            .unwrap()
                            .0;
                    }
                    assert_eq!(jumped.state(), stepped.state());
                    checked_jump = true;
                }
                for claim in sim.state().surface_claims().values() {
                    if claim.occupied_by.is_some() {
                        assert_eq!(claim.occupied_by, claim.reserved_by);
                    }
                }
            }
        }
        assert_eq!(arrivals.len(), 2);
        assert!(checked_jump);
        let decoded: shadow_tower::operations::Journal =
            serde_json::from_slice(&serde_json::to_vec(&journal).unwrap()).unwrap();
        assert_eq!(decoded.replay().unwrap(), finished);
        eprintln!(
            "rolling arrivals: final tick {}, overlapping arrivals {overlapping}",
            finished.tick()
        );
    }

    #[test]
    fn following_departures_queue_on_the_map_and_replay() {
        use shadow_tower::operations::Attempt;
        let geometry = Geometry::load(Path::new("config/kpdx-following-departures.json")).unwrap();
        let (finished, journal) = shadow_tower::operations::run_resource_aware(
            geometry.scenario.clone(),
            geometry.config.horizon,
        )
        .unwrap();
        assert!(
            finished.state().complete(),
            "unfinished: {:?}",
            finished.state().flights()
        );
        let mut sim = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        let mut max_taxi = 0;
        let mut queued = 0;
        let mut last = std::collections::BTreeMap::<String, (u64, f64, f64)>::new();
        let mut checked_jump = false;
        for attempt in &journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                sim = sim.replay::<AirportModel>(record).unwrap();
                let mut taxi = 0;
                for (id, f) in sim.state().flights() {
                    if f.phase() != Phase::TaxiingOut {
                        continue;
                    }
                    taxi += 1;
                    let m = f.taxi_motion().unwrap();
                    assert!(
                        m.progress_m
                            <= *geometry.scenario.surface.as_ref().unwrap().flights[id]
                                .departure
                                .stages[1]
                                .last()
                                .unwrap()
                    );
                    let pose = geometry.aircraft(id, f, sim.tick()).observation;
                    assert_eq!(pose.velocity_ms, Some(m.speed_mps));
                    let traffic = geometry.traffic(id, f, sim.tick(), sim.state().airport_graph());
                    assert_eq!(traffic["moving"], m.speed_mps > 0.0);
                    if let Some((t, p, v)) = last.get(id) {
                        assert!(m.progress_m >= *p);
                        if sim.tick() == t + 1 {
                            assert!(m.speed_mps - v <= 0.500001);
                            assert!(v - m.speed_mps <= 1.000001);
                            assert!(m.progress_m - p <= 7.000001);
                        }
                        if m.speed_mps == 0.0 && m.progress_m == *p && sim.tick() > *t {
                            queued += 1;
                            // Waiting advances the clock, never the rendered position.
                            assert_eq!(
                                pose.latitude,
                                geometry
                                    .aircraft(id, f, sim.tick() + 50)
                                    .observation
                                    .latitude
                            );
                            assert_eq!(
                                pose.longitude,
                                geometry
                                    .aircraft(id, f, sim.tick() + 50)
                                    .observation
                                    .longitude
                            );
                        }
                    }
                    last.insert(id.clone(), (sim.tick(), m.progress_m, m.speed_mps));
                }
                max_taxi = max_taxi.max(taxi);
                if taxi >= 3 && !checked_jump {
                    let target = sim.tick() + 20;
                    let jumped = sim
                        .propose::<AirportModel>(target, Action::Advance)
                        .unwrap()
                        .0;
                    let mut stepped = sim.clone();
                    for tick in sim.tick() + 1..=target {
                        stepped = stepped
                            .propose::<AirportModel>(tick, Action::Advance)
                            .unwrap()
                            .0;
                    }
                    assert_eq!(jumped.state(), stepped.state());
                    let id = sim.state().flights().keys().next().unwrap();
                    assert!(matches!(
                        sim.propose::<AirportModel>(
                            target,
                            Action::Clear {
                                flight_id: id.clone(),
                                permission: shadow_tower::operations::Permission::TaxiOut
                            }
                        ),
                        Err(shadow_sim_core::Error::Domain(
                            shadow_tower::operations::Rejection::AdvanceRequired { .. }
                        ))
                    ));
                    checked_jump = true;
                }
                for claim in sim.state().surface_claims().values() {
                    if claim.occupied_by.is_some() {
                        assert_eq!(claim.occupied_by, claim.reserved_by);
                    }
                }
            }
        }
        assert_eq!(sim, finished);
        assert!(max_taxi >= 3, "only {max_taxi} simultaneously taxiing");
        assert!(queued > 0, "no stopped queue observed");
        assert!(checked_jump);
        let serialized = serde_json::to_vec(&journal).unwrap();
        let decoded: shadow_tower::operations::Journal =
            serde_json::from_slice(&serialized).unwrap();
        assert_eq!(decoded.replay().unwrap(), finished);
        eprintln!(
            "following: six departures finished at {}, max taxi {}, queued samples {}",
            sim.tick(),
            max_taxi,
            queued
        );
    }

    #[test]
    fn multiple_stand_departures_load_and_finish() {
        let geometry =
            Geometry::load(Path::new("config/kpdx-multi-stand-departures.json")).unwrap();
        assert_eq!(geometry.scenario.flights.len(), 6);
        let initial = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        assert!(initial
            .state()
            .surface_claims()
            .values()
            .all(|c| c.occupied_by.is_none()));
        assert!(initial
            .state()
            .flights()
            .values()
            .all(|f| f.phase() == Phase::Scheduled));
        let (spawned, _) = initial.propose::<AirportModel>(0, Action::Advance).unwrap();
        let waiting: Vec<_> = spawned
            .state()
            .flights()
            .iter()
            .filter(|(_, f)| f.phase() == Phase::Scheduled)
            .collect();
        assert!(
            !waiting.is_empty(),
            "adjacent footprints should delay spawning"
        );
        for (id, flight) in waiting {
            assert_eq!(
                spawned
                    .state()
                    .stand_owner(&flight.plan().origin_stand)
                    .unwrap(),
                None
            );
            assert!(spawned
                .state()
                .surface_claims()
                .values()
                .all(|c| c.occupied_by.as_ref() != Some(id) && c.reserved_by.as_ref() != Some(id)));
            let traffic = geometry.traffic(id, flight, 0, spawned.state().airport_graph());
            assert!(traffic["pose"].is_null());
            assert_eq!(traffic["tracking_status"], "scheduled");
        }
        assert_eq!(
            spawned
                .propose::<AirportModel>(0, Action::Advance)
                .unwrap()
                .0
                .state(),
            spawned.state()
        );
        let (sim, journal) =
            shadow_tower::operations::run_resource_aware(geometry.scenario.clone(), 10000).unwrap();
        assert!(
            sim.state().complete(),
            "unfinished: {:?}",
            sim.state()
                .flights()
                .iter()
                .map(|(id, f)| (id, f.phase()))
                .collect::<Vec<_>>()
        );
        assert!(sim
            .state()
            .flights()
            .values()
            .all(|f| f.phase() == Phase::Departed));
        assert_eq!(sim, journal.replay().unwrap());
        eprintln!("six stands: completed at tick {}", sim.tick());
    }

    #[test]
    fn published_departures_handoff_without_returning_or_holding_runway() {
        let geometry = Geometry::load(Path::new("config/kpdx-published-departures.json")).unwrap();
        let (finished, journal) =
            shadow_tower::operations::run_resource_aware(geometry.scenario.clone(), 10000).unwrap();
        assert!(finished.state().complete());
        assert!(finished
            .state()
            .flights()
            .values()
            .all(|f| f.phase() == Phase::Departed));
        assert!(finished.state().runway_owner().is_none());
        for stand in &geometry.scenario.stands {
            assert!(finished.state().stand_owner(stand).unwrap().is_none());
        }
        assert!(finished
            .state()
            .surface_claims()
            .values()
            .all(|c| c.reserved_by.is_none() && c.occupied_by.is_none()));
        assert_eq!(finished, journal.replay().unwrap());
        let metrics = shadow_tower::operations_benchmark::metrics(&finished, &journal);
        assert_eq!(metrics.accepted_clearances, 6);
        assert_eq!(metrics.departed_flights, 2);
        assert_eq!(metrics.parked_flights, 0);
        assert!(!finished
            .state()
            .airport_graph()
            .movements
            .contains_key("FLIGHT_A/land"));
        for id in ["FLIGHT_A", "FLIGHT_B"] {
            let start = journal
                .attempts
                .iter()
                .find_map(|a| match a {
                    shadow_tower::operations::Attempt::Accepted { record } => {
                        record.events.iter().find_map(|e| match &e.kind {
                            shadow_tower::operations::EventKind::PhaseChanged {
                                to: Phase::Departing,
                                ..
                            } if e.flight_id == id => Some(record.tick),
                            _ => None,
                        })
                    }
                    _ => None,
                })
                .unwrap();
            let sim = journal.replay_at(start).unwrap();
            assert_ne!(sim.state().runway_owner(), Some(id));
            let traffic = geometry.traffic(
                id,
                &sim.state().flights()[id],
                start,
                sim.state().airport_graph(),
            );
            let edge = traffic["active_published_edge"].as_str().unwrap();
            assert!(edge.ends_with("/010") && sim.state().airport_graph().edges.contains_key(edge));
            assert_eq!(traffic["trajectory_stage"], "published_departure");
            let final_traffic = geometry.traffic(
                id,
                &finished.state().flights()[id],
                finished.tick(),
                finished.state().airport_graph(),
            );
            assert!(final_traffic["active_published_edge"].is_null());
            assert_eq!(
                final_traffic["tracking_status"],
                "handed_off_last_known_pose"
            );
            assert_eq!(
                final_traffic["pose"]["observed_at"],
                finished.state().flights()[id].phase_started_tick()
            );
            assert!(final_traffic["pose"]["velocity_ms"].as_f64().unwrap() > 0.);
            assert!(final_traffic["handoff"]["edge_id"]
                .as_str()
                .unwrap()
                .ends_with("/020"));
            assert!(final_traffic["handoff"]["edge_fraction"].as_f64().unwrap() < 1.);
        }
        eprintln!("published departures finish at tick {}", finished.tick());
    }

    #[test]
    fn published_context_resolves_and_survives_scenario_roundtrip() {
        let geometry = Geometry::load(Path::new("config/kpdx-procedure-context.json")).unwrap();
        let context = geometry.scenario.procedures.as_ref().unwrap();
        assert_eq!(context.catalog.airport_id, "KPDX");
        assert_eq!(context.flight_routes.len(), 2);
        let encoded = serde_json::to_string(&geometry.scenario).unwrap();
        let decoded: Scenario = serde_json::from_str(&encoded).unwrap();
        assert_eq!(geometry.scenario, decoded);
        State::from_scenario(&decoded).unwrap();
    }

    #[test]
    fn segmented_routes_complete_and_allow_parallel_ground_movement() {
        let geometry = Geometry::load(Path::new("config/kpdx-segmented-flight.json")).unwrap();
        let (finished, journal) =
            shadow_tower::operations::run_resource_aware(geometry.scenario.clone(), 10000).unwrap();
        assert!(
            finished.state().complete(),
            "incomplete: {:?}",
            finished.state().flights()
        );
        let mut sim = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
        let mut parallel = 0;
        let mut conflicts = 0;
        for attempt in &journal.attempts {
            if let shadow_tower::operations::Attempt::Accepted { record } = attempt {
                sim = sim.replay::<AirportModel>(record).unwrap();
                for (id, flight) in sim.state().flights() {
                    let traffic =
                        geometry.traffic(id, flight, record.tick, sim.state().airport_graph());
                    assert_eq!(
                        traffic["pose"],
                        serde_json::to_value(
                            geometry.aircraft(id, flight, record.tick).observation
                        )
                        .unwrap()
                    );
                    assert_eq!(traffic["tick"], record.tick);
                    assert!(traffic["active_published_edge"].is_null());
                    if let Some(edge) = traffic["ground_edge"].as_str() {
                        assert!(sim.state().airport_graph().edges.contains_key(edge));
                        assert!(matches!(
                            flight.phase(),
                            Phase::PushingBack
                                | Phase::TaxiingOut
                                | Phase::ExitingRunway
                                | Phase::TaxiingIn
                        ));
                    }
                    if let Some(node) = traffic["at_node"].as_str() {
                        assert!(sim.state().airport_graph().nodes.contains_key(node));
                    }
                    if flight.phase() == Phase::Circuit {
                        assert_eq!(traffic["trajectory_stage"], "fictional_circuit");
                        assert!(traffic["ground_edge"].is_null());
                    }
                }

                if record.action == Action::Advance && [0, 67, 438].contains(&record.tick) {
                    let before = sim.state().clone();
                    let permission = if record.tick == 0 {
                        Permission::Pushback
                    } else {
                        Permission::TaxiOut
                    };
                    let report = sim
                        .state()
                        .assess_clearance(record.tick, "FLIGHT_A", permission);
                    assert_eq!(report.allowed, record.tick != 67);
                    assert_eq!(sim.state(), &before);
                    if record.tick == 67 {
                        assert!(report.explanation.contains("FLIGHT_B"));
                        assert!(report
                            .blockers
                            .iter()
                            .any(|b| b.owner == "FLIGHT_B" && !b.reserved_sections.is_empty()));
                    }
                    if record.tick == 0 {
                        assert!(report.downstream_relationships.iter().any(|r|r.other_movement=="FLIGHT_B/taxi_out" && r.kind==shadow_tower::operations_graph::RelationKind::CommonClearancePoint));
                    }
                }

                if sim
                    .state()
                    .flights()
                    .values()
                    .filter(|f| {
                        matches!(
                            f.phase(),
                            Phase::PushingBack
                                | Phase::TaxiingOut
                                | Phase::ExitingRunway
                                | Phase::TaxiingIn
                        )
                    })
                    .count()
                    > 1
                {
                    parallel += 1;
                }
                for (id, flight) in sim.state().flights() {
                    if let Some(permission) = flight.pending_permission(record.tick) {
                        if matches!(sim.propose::<AirportModel>(record.tick, Action::Clear { flight_id: id.clone(), permission }), Err(shadow_sim_core::Error::Domain(shadow_tower::operations::Rejection::ResourceBusy { resource, .. })) if resource.starts_with("taxi/"))
                        {
                            conflicts += 1;
                        }
                    }
                }
                for claim in sim.state().surface_claims().values() {
                    if claim.occupied_by.is_some() {
                        assert_eq!(claim.occupied_by, claim.reserved_by);
                    }
                }
            }
        }
        assert!(parallel > 0, "no simultaneous ground movement");
        assert!(
            conflicts > 0,
            "mapped section conflicts were never exercised"
        );
        assert_eq!(sim, journal.replay().unwrap());
        let mut coarse = geometry.scenario.clone();
        coarse.version = 1;
        coarse.surface = None;
        let (coarse, _) = shadow_tower::operations::run_resource_aware(coarse, 10000).unwrap();
        eprintln!(
            "same-schedule coarse finish={} section_conflict_checks={conflicts}",
            coarse.tick()
        );
        let mut broken = geometry.scenario.clone();
        broken
            .surface
            .as_mut()
            .unwrap()
            .flights
            .get_mut("FLIGHT_A")
            .unwrap()
            .departure
            .stages[0][1] = f64::NAN;
        assert!(State::from_scenario(&broken).is_err());
        eprintln!(
            "segmented finish={} parallel_updates={} sections={}",
            finished.tick(),
            parallel,
            geometry.scenario.surface.as_ref().unwrap().sections.len()
        );
    }

    #[test]
    fn both_aircraft_push_tail_first_and_taxi_nose_first() {
        let geometry = Geometry::load(Path::new("config/kpdx-multi-flight.json")).unwrap();
        for plan in &geometry.scenario.flights {
            let initial = Simulation::new(State::from_scenario(&geometry.scenario).unwrap());
            let parked = geometry.aircraft(&plan.id, &initial.state().flights()[&plan.id], 0);
            let (pushed, _) = initial
                .propose::<AirportModel>(
                    plan.release_tick,
                    Action::Clear {
                        flight_id: plan.id.clone(),
                        permission: Permission::Pushback,
                    },
                )
                .unwrap();
            let flight = &pushed.state().flights()[&plan.id];
            let first = geometry.aircraft(&plan.id, flight, plan.release_tick);
            assert_eq!(
                parked.observation.heading_deg,
                first.observation.heading_deg
            );
            let check = |flight: &Flight, tick, direction: f64| {
                let a = geometry.aircraft(&plan.id, flight, tick).observation;
                let b = geometry.aircraft(&plan.id, flight, tick + 1).observation;
                let north = b.latitude - a.latitude;
                let east = (b.longitude - a.longitude) * a.latitude.to_radians().cos();
                let heading = a.heading_deg.unwrap().to_radians();
                let alignment = (north * heading.cos() + east * heading.sin()) / north.hypot(east);
                assert!(
                    alignment * direction > 0.99,
                    "{} nose versus travel: {alignment}",
                    plan.id
                );
            };
            check(flight, plan.release_tick + 1, -1.);
            let taxi_tick = plan.release_tick + plan.durations.pushback;
            let (ready, _) = pushed
                .propose::<AirportModel>(taxi_tick, Action::Advance)
                .unwrap();
            let (taxiing, _) = ready
                .propose::<AirportModel>(
                    taxi_tick,
                    Action::Clear {
                        flight_id: plan.id.clone(),
                        permission: Permission::TaxiOut,
                    },
                )
                .unwrap();
            check(&taxiing.state().flights()[&plan.id], taxi_tick + 1, 1.);
        }
    }
}
