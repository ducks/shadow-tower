use crate::{
    agents::Model,
    domain::{Aircraft, CockpitTransmission, Recording, Snapshot, Transmission},
    radio::Speech,
    traffic::{self, Tracker},
};
use askama::Template;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{sse::Event, Html, IntoResponse, Sse},
    routing::{get, post},
    Router,
};
use std::{
    convert::Infallible,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, Mutex};
use tokio_stream::{wrappers::BroadcastStream, StreamExt};
use tower_http::services::ServeDir;

#[derive(Template)]
#[template(path = "index.html")]
struct Page {
    view_only: bool,
    airport: crate::domain::Airport,
}
#[derive(Clone)]
pub struct App {
    view_only: bool,
    inner: Arc<Mutex<Sim>>,
    events: broadcast::Sender<String>,
    jobs: mpsc::Sender<Job>,
    cockpit_jobs: mpsc::Sender<CockpitJob>,
    data: PathBuf,
    store: crate::store::Store,
}
#[derive(Clone)]
struct Job {
    created: Instant,
    generation: u64,
    agent_mode: crate::agents::AgentMode,
    aircraft: Aircraft,
    traffic: Vec<Aircraft>,
    recent: Vec<Transmission>,
    runway_occupancy: Option<String>,
    clearance_action: Option<crate::clearance::Action>,
    decision_id: Option<String>,
    flight_plan: Option<crate::flight_plan::FlightPlan>,
}
struct CockpitJob {
    generation: u64,
    flight_id: String,
    pilot: crate::world::PilotIdentity,
    aircraft: Aircraft,
    radio: Vec<Transmission>,
    cockpit: Vec<CockpitTransmission>,
}
struct Sim {
    broadcast_program: Option<crate::broadcast_program::Program>,
    package: crate::airport_package::Package,
    world: crate::world::World,
    openap_departure: Option<crate::departure::OpenApDeparture>,
    departure_uses_openap: bool,
    circuit_enabled: bool,
    landing_enabled: bool,
    arrival_taxi_enabled: bool,
    turnaround_seconds: Option<u64>,
    turnaround_remaining: Option<u64>,
    original_mode: String,
    original_uses_openap: bool,
    departure_step_seconds: u64,
    departure_release_tick: u64,
    departure_ready_tick: u64,
    taxi_plan: Option<crate::departure::TaxiPlan>,
    next_plan: usize,
    spawn_interval: u64,
    assessment_interval: u64,
    window_seconds: u64,
    tick: u64,
    playing: bool,
    generation: u64,
    mode: String,
    source_mode: String,
    live_max_age: u64,
    status: String,
    configured_status: String,
    transmissions: Vec<Transmission>,
    frames: Vec<Snapshot>,
    replay: Vec<Snapshot>,
    replay_index: usize,
}
impl Sim {
    fn aircraft(&self) -> Vec<Aircraft> {
        let mut aircraft = self.world.tracker.aircraft();
        for item in &mut aircraft {
            if self.mode == "simulation" {
                if let Some(flight) = self
                    .world
                    .active_flights
                    .iter()
                    .find(|f| f.arrival.observation().icao24 == item.observation.icao24)
                {
                    item.assigned_heading_deg = flight.arrival.target_heading();
                    item.assigned_altitude_ft = flight.arrival.target_altitude_ft();
                    item.flight_id = Some(flight.id.clone());
                }
                item.schedule_match =
                    crate::schedule::unique_match(&self.world.schedule, &item.observation.callsign)
                        .cloned();
            }
            if self.mode == "departure" {
                if let Some(frame) = &self.world.departure_frame {
                    item.inferred_phase = frame.phase.into();
                }
                item.flight_id = self.world.departure_id.clone();
                item.takeoff_cleared = self.world.departure_state.is_cleared();
                item.schedule_match =
                    crate::schedule::unique_match(&self.world.schedule, &item.observation.callsign)
                        .cloned();
            }
            if item.observation.source == "opensky" && item.observation.callsign_reported {
                item.schedule_match =
                    crate::schedule::unique_match(&self.world.schedule, &item.observation.callsign)
                        .cloned();
            }
        }
        aircraft
    }
    fn snapshot(&self) -> Snapshot {
        if self.mode == "replay" || self.mode == "replay_ai" {
            if let Some(frame) = self.replay.get(self.replay_index.saturating_sub(1)) {
                let mut frame = frame.clone();
                frame.mode = self.mode.clone();
                if self.mode == "replay_ai" {
                    frame.cockpit_transmissions.clear();
                    frame.transmissions = self.transmissions.clone();
                }
                frame.playing = self.playing;
                frame.generation = self.generation;
                frame.openap_available = self.openap_departure.is_some();
                frame.status = self.status.clone();
                frame.broadcast_program = self.broadcast_program.as_ref().map(|p| p.view());
                return frame;
            }
        }
        Snapshot {
            broadcast_program: self.broadcast_program.as_ref().map(|p| p.view()),
            departure_progress: (self.mode == "departure")
                .then(|| self.world.departure_progress.clone()),
            flight_plan: if self.mode == "departure" {
                self.world.flight_plan.clone()
            } else {
                None
            },
            openap_available: self.openap_departure.is_some(),
            trajectory: if self.mode == "departure" {
                Some(
                    self.openap_departure
                        .as_ref()
                        .filter(|_| self.departure_uses_openap)
                        .map_or(crate::departure::TrajectorySource::Scripted, |profile| {
                            profile.source()
                        }),
                )
            } else {
                None
            },
            cockpit_transmissions: if self.mode == "departure" {
                self.world.cockpit_conversation.clone()
            } else {
                vec![]
            },
            runway_occupancy: if self.mode == "departure" {
                self.world.departure_frame.as_ref().map(|f| {
                    if self.world.landing_cleared_at.is_some()
                        && f.observation.on_ground != Some(true)
                    {
                        format!(
                            "{} RESERVED FOR LANDING · SIMULATED",
                            self.package.manifest.radio.runway
                        )
                    } else if f.runway_occupied {
                        format!(
                            "{} OCCUPIED · SIMULATED",
                            self.package.manifest.radio.runway
                        )
                    } else {
                        format!("{} CLEAR · SIMULATED", self.package.manifest.radio.runway)
                    }
                })
            } else {
                None
            },
            flight_id: if self.mode == "departure" {
                self.world.departure_id.clone()
            } else if self.mode == "simulation" {
                self.world.active_flights.first().map(|f| f.id.clone())
            } else {
                None
            },
            tick: self.tick,
            aircraft: self.aircraft(),
            transmissions: self.transmissions.clone(),
            mode: self.mode.clone(),
            status: self.status.clone(),
            playing: self.playing,
            generation: self.generation,
            schedule: {
                let mut board = self.world.schedule.clone();
                if self.mode == "departure"
                    && self
                        .world
                        .flight_plan
                        .as_ref()
                        .is_some_and(|p| p.circuit_enabled)
                {
                    board.status=if self.world.flight_plan.as_ref().is_some_and(|p|p.arrival_taxi.is_some()) {"Fictional round trip · separate landing and arrival-taxi clearances"} else if self.world.flight_plan.as_ref().is_some_and(|p|p.landing_plan.is_some()) { "Fictional local circuit and cleared landing · stops on runway after rollout" } else { "Fictional local circuit · simulation pauses at return entry · approach and landing not yet simulated" }.into();
                }
                board
            },
        }
    }
}
impl App {
    pub async fn new(
        package: crate::airport_package::Package,
        data: PathBuf,
    ) -> anyhow::Result<Self> {
        let view_only = match std::env::var("SHADOW_VIEW_ONLY").as_deref() {
            Ok("1") => true,
            Ok("0") | Err(std::env::VarError::NotPresent) => false,
            _ => anyhow::bail!("SHADOW_VIEW_ONLY must be 0 or 1"),
        };
        let mut airport = package.airport.clone();
        tokio::fs::create_dir_all(data.join("audio")).await?;
        let source_mode = std::env::var("SHADOW_TELEMETRY").unwrap_or_else(|_| "live".into());
        anyhow::ensure!(
            matches!(
                source_mode.as_str(),
                "live" | "synthetic" | "simulation" | "departure"
            ),
            "SHADOW_TELEMETRY must be live, synthetic, simulation, or departure"
        );
        anyhow::ensure!(
            package.bundled || matches!(source_mode.as_str(), "departure" | "live"),
            "legacy synthetic/arrival demos are bundled fixtures; use departure or live for custom scenarios"
        );
        let live = if source_mode == "live" {
            Some(crate::opensky::OpenSky::from_env(&airport)?)
        } else {
            None
        };
        let max_age = live
            .as_ref()
            .map(|p| p.poll_seconds().saturating_mul(2).clamp(60, 900))
            .unwrap_or(30);
        let schedule = if source_mode == "live" {
            crate::schedule::Schedule::from_env(&airport.icao)?
        } else {
            None
        };
        let openap_departure = {
            match std::env::var_os("SHADOW_OPENAP_DATA_DIR") {
                Some(path) => {
                    let aircraft =
                        std::env::var("SHADOW_OPENAP_AIRCRAFT").unwrap_or_else(|_| "A320".into());
                    Some(crate::departure::OpenApDeparture::from_data(
                        std::path::Path::new(&path),
                        &aircraft,
                    )?)
                }
                None => None,
            }
        };
        let arrival_taxi_enabled = std::env::var("SHADOW_ARRIVAL_TAXI").as_deref() == Ok("1");
        let turnaround_seconds = std::env::var("SHADOW_TURNAROUND_SECONDS")
            .ok()
            .map(|value| -> anyhow::Result<u64> {
                let seconds: u64 = value.parse()?;
                anyhow::ensure!(
                    (1..=3600).contains(&seconds),
                    "SHADOW_TURNAROUND_SECONDS must be 1..=3600"
                );
                anyhow::ensure!(
                    arrival_taxi_enabled && source_mode == "departure",
                    "turnaround requires departure mode and arrival taxi"
                );
                Ok(seconds)
            })
            .transpose()?;
        let landing_enabled = std::env::var("SHADOW_LANDING").as_deref() == Ok("1");
        let circuit_enabled = std::env::var("SHADOW_CIRCUIT").as_deref() == Ok("1");
        let departure_uses_openap = source_mode == "departure" && openap_departure.is_some();
        let departure_step_seconds = std::env::var("SHADOW_DEPARTURE_STEP_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| (1..=15).contains(v))
            .unwrap_or(1);
        let departure_release_tick = std::env::var("SHADOW_DEPARTURE_RELEASE_TICK")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let taxi_plan = if matches!(
            std::env::var("SHADOW_TAXI_DEMO").as_deref(),
            Ok("configured" | "c12")
        ) {
            Some(crate::departure::TaxiPlan::from_bundle(
                &package.departure_taxi.to_string(),
                &airport.icao,
                package.manifest.elevation_m,
            )?)
        } else if std::env::var("SHADOW_TAXI_DEMO").as_deref() == Ok("traced") {
            Some(crate::departure::TaxiPlan::from_bundle(
                &package
                    .traced_taxi
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("scenario has no traced taxi route"))?
                    .to_string(),
                &airport.icao,
                package.manifest.elevation_m,
            )?)
        } else if std::env::var("SHADOW_TAXI_DEMO").as_deref() == Ok("1") {
            Some(crate::departure::TaxiPlan::fictional(
                &package.runway,
                package.manifest.elevation_m,
            )?)
        } else {
            None
        };
        if let Some(plan) = &taxi_plan {
            if plan.source().is_object() {
                airport.taxi_trace = Some(plan.source());
            }
        }
        let taxi_ticks = taxi_plan
            .as_ref()
            .map_or(0, |p| p.duration_ticks(departure_step_seconds));
        let departure_ready_tick = if taxi_plan
            .as_ref()
            .is_some_and(|p| p.requires_ground_clearance())
        {
            u64::MAX
        } else {
            departure_release_tick
                .checked_add(taxi_ticks)
                .ok_or_else(|| anyhow::anyhow!("departure release tick overflows taxi duration"))?
        };
        let mut broadcast_program = crate::broadcast_program::Schedule::from_env()?
            .map(|schedule| crate::broadcast_program::Program::new(schedule, unix_now()));
        if broadcast_program.is_some() {
            anyhow::ensure!(
                source_mode == "departure"
                    && circuit_enabled
                    && landing_enabled
                    && arrival_taxi_enabled
                    && taxi_plan
                        .as_ref()
                        .is_some_and(|p| p.requires_ground_clearance()),
                "scheduled replay requires a complete clearance-gated round-trip scenario"
            );
            anyhow::ensure!(
                turnaround_seconds.is_none(),
                "scheduled replay and turnaround are mutually exclusive"
            );
            anyhow::ensure!(
                std::env::var("SHADOW_GROUND_CONTROLLER").as_deref() != Ok("scripted")
                    && std::env::var("SHADOW_TOWER_CONTROLLER").as_deref() != Ok("scripted"),
                "scheduled replay requires AI controllers, not scripted policies"
            );
        }
        let cached = if broadcast_program.is_some() {
            crate::broadcast_program::Archive::load(&data, &airport.icao, &package.manifest.id)
                .await?
        } else {
            None
        };
        // An archive takes precedence once the first flight completes. Until
        // then, reserve each attempt durably so restarts cannot repeat it.
        if cached.is_none() {
            if let Some(program) = &mut broadcast_program {
                if let Some(saved) = crate::broadcast_program::BootstrapSchedule::load(
                    &data,
                    &airport.icao,
                    &package.manifest.id,
                )
                .await?
                {
                    if saved.next_live_at > unix_now() {
                        program.live_started_at = None;
                        program.next_live_at = saved.next_live_at;
                    }
                }
            }
        }
        let mut initial_replay = vec![];
        if let (Some(program), Some(archive)) = (&mut broadcast_program, cached) {
            program.recorded_at = Some(archive.recorded_at);
            if archive.next_live_at > unix_now() {
                program.live_started_at = None;
                program.next_live_at = archive
                    .next_live_at
                    .min(program.schedule.next_slot(unix_now()));
                airport = archive.recording.airport;
            }
            initial_replay = archive.recording.frames;
        }
        let start_in_replay = broadcast_program
            .as_ref()
            .is_some_and(|p| p.live_started_at.is_none());
        let store = crate::store::Store::open(&data.join("flights.sqlite3")).await?;
        let arrival = crate::simulation::Arrival::new();
        let flight_id = if source_mode == "simulation" {
            let id = uuid::Uuid::new_v4().to_string();
            store
                .create(
                    &id,
                    arrival.observation(),
                    Some(crate::scenario::ARRIVALS[0]),
                )
                .await?;
            Some(id)
        } else {
            None
        };
        let (departure_id, pilot, flight_plan) = if source_mode == "departure" && !start_in_replay {
            let id = uuid::Uuid::new_v4().to_string();
            let mut frame = taxi_plan.as_ref().map_or_else(
                || crate::departure::frame(&package.runway, 0),
                |plan| plan.frame(0, 0),
            );
            package.identify(&mut frame);
            let pilot = crate::world::PilotIdentity {
                id: uuid::Uuid::new_v4().to_string(),
                flight_id: id.clone(),
            };
            let plan = store
                .create_departure(
                    &id,
                    &frame.observation,
                    &pilot.id,
                    openap_departure
                        .as_ref()
                        .map_or(crate::departure::TrajectorySource::Scripted, |profile| {
                            profile.source()
                        }),
                    crate::flight_plan::DepartureTiming {
                        package: package.clone(),
                        arrival_taxi_enabled,
                        landing_enabled,
                        circuit_enabled,
                        seconds_per_tick: departure_step_seconds,
                        release_tick: departure_release_tick,
                        ready_tick: departure_ready_tick,
                        ground_route: taxi_plan.as_ref().map(|p| p.source()),
                    },
                )
                .await?;
            (Some(id), Some(pilot), Some(plan))
        } else {
            (None, None, None)
        };
        let model = Model::from_env()?;
        anyhow::ensure!(
            broadcast_program.is_none() || model.is_some(),
            "scheduled replay requires a configured model"
        );
        let speech = Speech::from_env(&data.join("audio"))?;
        let status = if std::env::var("SHADOW_TOWER_CONTROLLER").as_deref() == Ok("scripted") {
            if std::env::var("SHADOW_GROUND_CONTROLLER").as_deref() == Ok("scripted") {
                "Scripted ground and tower controllers"
            } else {
                "Scripted tower controller"
            }
        } else if std::env::var("SHADOW_GROUND_CONTROLLER").as_deref() == Ok("scripted") {
            if model.is_some() {
                "Scripted ground controller · AI tower ready"
            } else {
                "Scripted ground controller · AI tower not configured"
            }
        } else if model.is_some() {
            if speech.is_some() {
                "AI radio ready"
            } else {
                "AI radio ready · neural TTS not configured"
            }
        } else {
            "AI radio not configured"
        };
        let initial_schedule = if source_mode == "simulation" {
            crate::scenario::board(1, &[0])
        } else if source_mode == "departure" {
            crate::scenario::departure_board("scheduled", departure_release_tick, &package.manifest)
        } else {
            crate::schedule::Board {
                status: if schedule.is_some() {
                    "Schedule connecting".into()
                } else {
                    "Schedule not configured".into()
                },
                ..Default::default()
            }
        };
        let initial_flights = flight_id
            .map(|id| {
                vec![crate::world::ActiveFlight {
                    id,
                    plan_index: 0,
                    started: 0,
                    arrival,
                }]
            })
            .unwrap_or_default();
        let (events, _) = broadcast::channel(64);
        let (jobs, rx) = mpsc::channel(8);
        let (cockpit_jobs, cockpit_rx) = mpsc::channel(4);
        let tracker = Tracker::with_max_age(max_age, &airport);
        let app = Self {
            view_only,
            inner: Arc::new(Mutex::new(Sim {
                broadcast_program,
                openap_departure,
                departure_uses_openap,
                circuit_enabled,
                landing_enabled,
                arrival_taxi_enabled,
                taxi_plan,
                departure_ready_tick,
                original_uses_openap: departure_uses_openap,
                turnaround_seconds,
                turnaround_remaining: None,
                package,
                original_mode: source_mode.clone(),
                world: crate::world::World::new(crate::world::WorldInit {
                    airport,
                    departure_id,
                    pilot,
                    flight_plan,
                    tracker,
                    schedule: initial_schedule,
                    active_flights: initial_flights,
                    departure_state: if taxi_ticks == 0 {
                        crate::kernel::DepartureState::scheduled(departure_release_tick)
                    } else {
                        crate::kernel::DepartureState::with_ready_tick(
                            departure_release_tick,
                            departure_ready_tick,
                        )
                        .expect("validated departure timing")
                    },
                }),
                departure_step_seconds,
                departure_release_tick,
                next_plan: if source_mode == "simulation" { 1 } else { 0 },
                spawn_interval: std::env::var("SHADOW_SIM_SPAWN_SECONDS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|v| (1..=3600).contains(v))
                    .unwrap_or(crate::scenario::SPAWN_INTERVAL_SECONDS),
                assessment_interval: std::env::var("SHADOW_ASSESS_SECONDS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|v| (1..=3600).contains(v))
                    .unwrap_or(30),
                window_seconds: std::env::var("SHADOW_SIM_WINDOW_SECONDS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                    .filter(|v| (1..=3600).contains(v))
                    .unwrap_or(crate::scenario::WINDOW_SECONDS),
                tick: 0,
                playing: true,
                generation: 0,
                mode: if start_in_replay {
                    "replay".into()
                } else {
                    source_mode.clone()
                },
                source_mode: source_mode.clone(),
                live_max_age: max_age,
                status: if start_in_replay {
                    "Recorded flight replay · no model calls".into()
                } else {
                    status.into()
                },
                configured_status: status.into(),
                transmissions: vec![],
                frames: vec![],
                replay: initial_replay,
                replay_index: 0,
            })),
            events,
            jobs,
            cockpit_jobs,
            data,
            store,
        };
        {
            let mut s = app.inner.lock().await;
            if start_in_replay {
                play_broadcast(&mut s);
            }
            if s.broadcast_program
                .as_ref()
                .is_some_and(|p| p.live_started_at.is_some())
            {
                // Startup can itself consume a due slot. Persist it before any
                // workers start, just as for a scheduled start during playback.
                save_broadcast_schedule(&app, &s).await?;
            }
        }
        tokio::spawn(clock(app.clone()));
        if let Some(provider) = live {
            tokio::spawn(live_feed(app.clone(), provider));
        }
        if let Some(provider) = schedule {
            tokio::spawn(schedule_feed(app.clone(), provider));
        }
        tokio::spawn(cockpit_loop(
            app.clone(),
            cockpit_rx,
            model.clone(),
            speech.clone(),
        ));
        tokio::spawn(radio_loop(app.clone(), rx, model, speech));
        Ok(app)
    }
    fn emit(&self, s: &Snapshot) {
        if let Ok(json) = serde_json::to_string(s) {
            let _ = self.events.send(json);
        }
    }
}
fn play_broadcast(s: &mut Sim) {
    s.generation += 1;
    s.replay_index = 0;
    s.frames.clear();
    s.playing = true;
    s.mode = if s.replay.is_empty() {
        "broadcast_wait"
    } else {
        "replay"
    }
    .into();
    s.status = if s.replay.is_empty() {
        "No completed recording yet · waiting for the next scheduled AI flight"
    } else {
        "Recorded flight replay · no model calls"
    }
    .into();
}

async fn save_broadcast_schedule(app: &App, s: &Sim) -> anyhow::Result<()> {
    let program = s.broadcast_program.as_ref().expect("broadcast enabled");
    if let Some(recorded_at) = program.recorded_at {
        crate::broadcast_program::Archive {
            version: 1,
            scenario_id: s.package.manifest.id.clone(),
            recorded_at,
            next_live_at: program.next_live_at,
            recording: Recording {
                version: 1,
                airport: s.world.airport.clone(),
                frames: s.replay.clone(),
            },
        }
        .save(&app.data)
        .await?;
    } else {
        crate::broadcast_program::BootstrapSchedule {
            version: 1,
            airport: s.world.airport.icao.clone(),
            scenario_id: s.package.manifest.id.clone(),
            next_live_at: program.next_live_at,
        }
        .save(&app.data)
        .await?;
    }
    Ok(())
}

async fn advance_broadcast(app: &App, s: &mut Sim) -> bool {
    let now = unix_now();
    let Some(program) = s.broadcast_program.as_mut() else {
        return false;
    };
    if program.live_started_at.is_some() && now >= program.next_live_at {
        program.next_live_at = program.schedule.next_slot(now);
    }
    if program.timed_out(now) {
        s.broadcast_program.as_mut().unwrap().finish(
            now,
            Some("Fresh AI flight timed out; keeping the last completed recording".into()),
        );
        play_broadcast(s);
        if let Err(error) = save_broadcast_schedule(app, s).await {
            tracing::error!(%error, "could not persist broadcast retry schedule");
            s.playing = false;
            s.status = "Broadcast storage unavailable · paused".into();
        }
        return true;
    }
    if program.due(now) {
        if reset_sim(app, s, "reset").await.is_err() {
            s.broadcast_program
                .as_mut()
                .unwrap()
                .finish(now, Some("Could not create the next AI flight".into()));
            play_broadcast(s);
        } else {
            s.broadcast_program.as_mut().unwrap().start(now);
        }
        // Remember this slot before making model calls, including bootstrap.
        if let Err(error) = save_broadcast_schedule(app, s).await {
            tracing::error!(%error, "could not persist broadcast start schedule");
            s.playing = false;
            s.status = "Broadcast storage unavailable · paused".into();
        }
        return true;
    }
    false
}

async fn complete_broadcast(app: &App, s: &mut Sim) {
    let now = unix_now();
    let next_live_at = s
        .broadcast_program
        .as_ref()
        .unwrap()
        .schedule
        .next_slot(now);
    let archive = crate::broadcast_program::Archive {
        version: 1,
        scenario_id: s.package.manifest.id.clone(),
        recorded_at: now,
        next_live_at,
        recording: Recording {
            version: 1,
            airport: s.world.airport.clone(),
            frames: s.frames.clone(),
        },
    };
    match archive.save(&app.data).await {
        Ok(()) => {
            s.replay = std::mem::take(&mut s.frames);
            let program = s.broadcast_program.as_mut().unwrap();
            program.recorded_at = Some(now);
            program.finish(now, None);
        }
        Err(error) => {
            tracing::error!(%error, "could not save completed broadcast flight");
            s.broadcast_program.as_mut().unwrap().finish(
                now,
                Some("Could not save fresh flight; keeping the last completed recording".into()),
            );
        }
    }
    play_broadcast(s);
}

async fn clock(app: App) {
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    loop {
        timer.tick().await;
        let mut s = app.inner.lock().await;
        if !s.playing {
            continue;
        }
        if advance_broadcast(&app, &mut s).await {
            app.emit(&s.snapshot());
            continue;
        }
        if s.mode == "broadcast_wait" {
            app.emit(&s.snapshot());
            continue;
        }
        if let Some(remaining) = s.turnaround_remaining {
            if remaining > 1 {
                s.turnaround_remaining = Some(remaining - 1);
                s.status = format!(
                    "Parked at {} · next departure in {} seconds",
                    s.package.manifest.radio.stand,
                    remaining - 1
                );
            } else if reset_sim(&app, &mut s, "reset").await.is_err() {
                s.playing = false;
                s.status = "Could not create next flight · simulation paused".into();
            }
            app.emit(&s.snapshot());
            continue;
        }
        if s.mode == "replay" || s.mode == "replay_ai" {
            if s.replay_index < s.replay.len() {
                s.replay_index += 1;
                if s.mode == "replay_ai"
                    && ((s.replay_index - 1) as u64).is_multiple_of(s.assessment_interval)
                {
                    enqueue(&app, &s);
                }
                let snapshot = s.snapshot();
                if s.mode == "replay_ai" && s.frames.len() < 3600 {
                    s.frames.push(snapshot.clone());
                }
                app.emit(&snapshot);
            } else if s.broadcast_program.is_some() && s.mode == "replay" {
                s.replay_index = 0;
                s.generation += 1;
                app.emit(&s.snapshot());
            } else {
                s.playing = false;
                s.status = "Replay complete".into();
                app.emit(&s.snapshot());
            }
            continue;
        }
        let tick = s.tick;
        if s.mode == "departure" {
            if !s.world.departure_state.is_due(tick) {
                s.world.schedule = crate::scenario::departure_board(
                    "scheduled",
                    s.departure_release_tick,
                    &s.package.manifest,
                );
                let snapshot = s.snapshot();
                if s.frames.len() < 3600 {
                    s.frames.push(snapshot.clone());
                }
                s.tick = s.tick.saturating_add(1);
                drop(s);
                app.emit(&snapshot);
                continue;
            }
            let model = match s
                .openap_departure
                .as_ref()
                .filter(|_| s.departure_uses_openap)
            {
                Some(profile) => crate::departure::MovementModel::OpenAp(profile),
                None => crate::departure::MovementModel::Scripted,
            };
            let mut transition = match crate::departure::step(
                s.world.departure_state,
                tick,
                s.departure_step_seconds,
                &s.package.runway,
                model,
                s.taxi_plan.as_ref(),
            ) {
                Ok(result) => result,
                Err(error) => {
                    tracing::error!(?error, "invalid departure simulation step");
                    s.playing = false;
                    s.status = "Invalid simulation step · simulation paused".into();
                    app.emit(&s.snapshot());
                    continue;
                }
            };
            if let Some(plan) = s
                .taxi_plan
                .as_ref()
                .filter(|p| p.requires_ground_clearance())
            {
                if !s.world.departure_state.is_ready(tick) {
                    transition.frame = Some(plan.controlled_frame(
                        s.world.ground_control,
                        tick,
                        s.departure_step_seconds,
                    ));
                }
            }
            let next_state = transition.state;
            let _event = transition.event;
            let Some(mut frame) = transition.frame else {
                continue;
            };
            s.package.identify(&mut frame);
            let mut circuit_started_tick = s.world.circuit_started_tick;
            if let Some(route) = s
                .world
                .flight_plan
                .as_ref()
                .filter(|p| p.circuit_enabled)
                .and_then(|p| p.airborne_route.as_ref())
            {
                match crate::circuit::extend(
                    frame.clone(),
                    circuit_started_tick,
                    tick,
                    s.departure_step_seconds,
                    route,
                ) {
                    Ok((next_frame, started)) => {
                        frame = next_frame;
                        circuit_started_tick = started;
                    }
                    Err(error) => {
                        tracing::error!(%error, "invalid circuit step");
                        s.playing = false;
                        s.status = "Circuit step unavailable · simulation paused".into();
                        app.emit(&s.snapshot());
                        continue;
                    }
                }
            }
            if let Some(landing) = s
                .world
                .flight_plan
                .as_ref()
                .and_then(|p| p.landing_plan.as_ref())
            {
                if let Some(cleared_at) = s.world.landing_cleared_at {
                    match landing.frame(frame.clone(), tick, cleared_at, s.departure_step_seconds) {
                        Ok(next) => frame = next,
                        Err(error) => {
                            tracing::error!(%error,"invalid landing step");
                            s.playing = false;
                            s.status = "Landing step unavailable · simulation paused".into();
                            app.emit(&s.snapshot());
                            continue;
                        }
                    }
                } else if frame.phase == "return entry reached" {
                    frame.phase = "awaiting landing clearance";
                }
            }
            if let Some(arrival) = s
                .world
                .flight_plan
                .as_ref()
                .and_then(|p| p.arrival_taxi.as_ref())
            {
                if let Some(cleared_at) = s.world.arrival_taxi_cleared_at {
                    match arrival.frame(frame.clone(), tick, cleared_at, s.departure_step_seconds) {
                        Ok(next) => frame = next,
                        Err(error) => {
                            tracing::error!(%error,"invalid arrival taxi step");
                            s.playing = false;
                            s.status = "Arrival taxi unavailable · simulation paused".into();
                            app.emit(&s.snapshot());
                            continue;
                        }
                    }
                } else if frame.phase == "landing complete" {
                    frame.phase = "awaiting arrival taxi";
                }
            }
            let phase_changed = s
                .world
                .departure_frame
                .as_ref()
                .is_none_or(|old| old.phase != frame.phase);
            let occupancy_changed = s
                .world
                .departure_frame
                .as_ref()
                .is_none_or(|old| old.runway_occupied != frame.runway_occupied);
            if let Some(id) = &s.world.departure_id {
                if let Err(error) = app
                    .store
                    .departure_tick(
                        id,
                        tick,
                        &frame.observation,
                        phase_changed.then_some(frame.phase),
                        frame.runway_occupied,
                        occupancy_changed,
                    )
                    .await
                {
                    tracing::error!(%error, "departure checkpoint failed");
                    s.playing = false;
                    s.status = "Flight storage unavailable · simulation paused".into();
                    app.emit(&s.snapshot());
                    continue;
                }
            }
            s.world.circuit_started_tick = circuit_started_tick;
            s.world.departure_progress.observe(tick, frame.phase);
            s.world.departure_state = next_state;
            s.world
                .tracker
                .update(vec![frame.observation.clone()], tick);
            s.world.schedule = crate::scenario::departure_board(
                frame.phase,
                s.departure_release_tick,
                &s.package.manifest,
            );
            let cockpit_trigger = phase_changed && frame.phase == "initial climb";
            s.world.departure_frame = Some(frame);
            if phase_changed && !tick.is_multiple_of(s.assessment_interval) {
                enqueue(&app, &s);
            }
            if cockpit_trigger {
                if let (Some(flight_id), Some(pilot), Some(aircraft)) = (
                    s.world.departure_id.clone(),
                    s.world.pilot.clone(),
                    s.aircraft().into_iter().next(),
                ) {
                    let job = CockpitJob {
                        generation: s.generation,
                        flight_id,
                        pilot,
                        aircraft,
                        radio: s.world.pilot_conversation.clone(),
                        cockpit: s.world.cockpit_conversation.clone(),
                    };
                    if app.cockpit_jobs.try_send(job).is_err() {
                        tracing::warn!("cockpit reaction queue full");
                    }
                }
            }
            if s.world.departure_frame.as_ref().is_some_and(|f| {
                matches!(
                    f.phase,
                    "awaiting landing clearance" | "awaiting arrival taxi"
                )
            }) {
                s.status = if s
                    .world
                    .departure_frame
                    .as_ref()
                    .is_some_and(|f| f.phase == "awaiting arrival taxi")
                {
                    "Awaiting arrival-taxi clearance · stopped on assigned runway"
                } else {
                    "Awaiting landing clearance · simulation clock held at return entry"
                }
                .into();
                let snapshot = s.snapshot();
                if (phase_changed || s.broadcast_program.is_some()) && s.frames.len() < 3600 {
                    s.frames.push(snapshot.clone());
                }
                enqueue(&app, &s);
                app.emit(&snapshot);
                continue;
            }
            let parked = s
                .world
                .departure_frame
                .as_ref()
                .is_some_and(|f| f.phase == "parked");
            let landing_complete = s
                .world
                .departure_frame
                .as_ref()
                .is_some_and(|f| f.phase == "landing complete");
            let circuit_enabled = s
                .world
                .flight_plan
                .as_ref()
                .is_some_and(|p| p.circuit_enabled);
            if s.world.departure_frame.as_ref().is_some_and(|frame| {
                parked
                    || landing_complete
                    || frame.phase == "return entry reached"
                    || (frame.phase == "departure complete" && !circuit_enabled)
            }) {
                s.playing = false;
                s.status = if parked {
                    "Parked at stand · round trip complete"
                } else if landing_complete {
                    "Landing complete · stopped on assigned runway · runway exit not simulated"
                } else if circuit_enabled {
                    "Circuit return entry reached · simulation paused before approach"
                } else if s.departure_uses_openap {
                    "OpenAP departure complete · return not yet simulated"
                } else {
                    "Scripted departure complete · return not yet simulated"
                }
                .into();
                if parked {
                    if let Some(seconds) = s.turnaround_seconds {
                        s.turnaround_remaining = Some(seconds);
                        s.playing = true;
                        s.status = format!(
                            "Parked at {} · next departure in {seconds} seconds",
                            s.package.manifest.radio.stand
                        );
                    }
                }
                let snapshot = s.snapshot();
                s.frames.push(snapshot.clone());
                app.emit(&snapshot);
                if parked && s.broadcast_program.is_some() {
                    complete_broadcast(&app, &mut s).await;
                }
                continue;
            }
        } else if s.mode == "simulation" {
            let mut next = s.world.active_flights.clone();
            let ended: Vec<_> = next
                .iter()
                .filter(|f| tick.saturating_sub(f.started) >= s.window_seconds)
                .cloned()
                .collect();
            next.retain(|f| tick.saturating_sub(f.started) < s.window_seconds);
            let mut spawned = None;
            if s.next_plan < crate::scenario::ARRIVALS.len()
                && tick >= s.next_plan as u64 * s.spawn_interval
            {
                let index = s.next_plan;
                let arrival = crate::simulation::Arrival::for_plan(index);
                let id = uuid::Uuid::new_v4().to_string();
                spawned = Some((
                    id.clone(),
                    arrival.observation().clone(),
                    crate::scenario::ARRIVALS[index],
                ));
                next.push(crate::world::ActiveFlight {
                    id,
                    plan_index: index,
                    started: tick,
                    arrival,
                });
            }
            let observations: Vec<_> = next
                .iter_mut()
                .map(|f| {
                    let observation = f.arrival.step(tick);
                    (
                        f.id.clone(),
                        observation,
                        f.arrival.target_heading(),
                        f.arrival.target_altitude_ft(),
                    )
                })
                .collect();
            if let Err(error) = app
                .store
                .simulation_tick(
                    tick,
                    observations.clone(),
                    ended.iter().map(|f| f.id.clone()).collect(),
                    spawned.clone(),
                )
                .await
            {
                tracing::error!(%error, "flight checkpoint failed");
                s.playing = false;
                s.status = "Flight storage unavailable · simulation paused".into();
                app.emit(&s.snapshot());
                continue;
            }
            if spawned.is_some() {
                s.next_plan += 1;
            }
            for flight in ended {
                s.world.tracker.remove(&flight.arrival.observation().icao24);
            }
            s.world.active_flights = next;
            let indices: Vec<_> = s
                .world
                .active_flights
                .iter()
                .map(|f| f.plan_index)
                .collect();
            s.world.schedule = crate::scenario::board(s.next_plan, &indices);
            s.world.tracker.update(
                observations
                    .into_iter()
                    .map(|(_, observation, _, _)| observation)
                    .collect(),
                tick,
            );
            if s.next_plan >= crate::scenario::ARRIVALS.len() && s.world.active_flights.is_empty() {
                s.playing = false;
                s.status = "Arrival scenario complete · landings not simulated".into();
                app.emit(&s.snapshot());
                continue;
            }
        } else if s.mode == "synthetic" {
            s.world.tracker.update(traffic::synthetic(tick), tick);
        } else {
            s.world.tracker.update(vec![], unix_now());
        }
        if tick.is_multiple_of(s.assessment_interval) {
            enqueue(&app, &s);
        }
        let snapshot = s.snapshot();
        if s.frames.len() < 3600 {
            s.frames.push(snapshot.clone());
        } else {
            s.status = "Recording limit reached (one hour)".into();
        }
        s.tick = s.tick.saturating_add(1);
        drop(s);
        app.emit(&snapshot);
    }
}
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn takeoff_decision_needed(s: &Sim) -> bool {
    s.world.departure_state.is_due(s.tick)
        && s.world.departure_state.is_ready(s.tick)
        && !s.world.departure_state.is_cleared()
        && s.world
            .departure_frame
            .as_ref()
            .is_some_and(|frame| matches!(frame.phase, "holding short" | "on runway"))
}

fn enqueue(app: &App, s: &Sim) {
    let mut clearance_action = if s.mode == "departure" && s.world.departure_state.is_due(s.tick) {
        s.taxi_plan
            .as_ref()
            .filter(|p| p.requires_ground_clearance())
            .and_then(|p| {
                s.world
                    .ground_control
                    .needed(s.tick, p.pushback_ticks(s.departure_step_seconds))
            })
    } else {
        None
    };
    if s.mode == "departure"
        && s.world.landing_cleared_at.is_none()
        && s.world
            .flight_plan
            .as_ref()
            .is_some_and(|p| p.landing_plan.is_some())
        && s.world
            .departure_frame
            .as_ref()
            .is_some_and(|f| f.phase == "awaiting landing clearance")
    {
        clearance_action = Some(crate::clearance::Action::Land);
    }
    if s.mode == "departure"
        && s.world.arrival_taxi_cleared_at.is_none()
        && s.world
            .flight_plan
            .as_ref()
            .is_some_and(|p| p.arrival_taxi.is_some())
        && s.world
            .departure_frame
            .as_ref()
            .is_some_and(|f| f.phase == "awaiting arrival taxi")
    {
        clearance_action = Some(crate::clearance::Action::TaxiIn);
    }
    if s.mode == "departure" && !takeoff_decision_needed(s) && clearance_action.is_none() {
        return;
    }
    let mut aircraft = if s.mode == "replay_ai" {
        s.snapshot().aircraft
    } else {
        s.aircraft()
    };
    aircraft.sort_by(|a, b| {
        let distance = |v: &Aircraft| {
            (v.observation.latitude - s.world.airport.latitude).powi(2)
                + ((v.observation.longitude - s.world.airport.longitude) * 0.7).powi(2)
        };
        distance(a).total_cmp(&distance(b))
    });
    // The model may only select identifiable and, in live mode, fresh aircraft.
    aircraft.retain(|a| {
        a.observation.callsign_reported
            && (s.mode == "replay_ai"
                || a.observation.source != "opensky"
                || unix_now().saturating_sub(a.observation.observed_at) <= 90)
    });
    aircraft.truncate(24);
    if let Some(a) = aircraft.iter().find(|a| {
        a.observation.callsign_reported
            && (s.mode == "replay_ai"
                || a.observation.source != "opensky"
                || unix_now().saturating_sub(a.observation.observed_at) <= 90)
    }) {
        let _ = app.jobs.try_send(Job {
            created: Instant::now(),
            generation: s.generation,
            agent_mode: match s.mode.as_str() {
                "simulation" => crate::agents::AgentMode::Simulation,
                "departure" => crate::agents::AgentMode::Departure,
                _ => crate::agents::AgentMode::Shadow,
            },
            aircraft: a.clone(),
            traffic: aircraft.clone(),
            recent: s.transmissions.iter().rev().take(6).cloned().collect(),
            runway_occupancy: s.snapshot().runway_occupancy,
            clearance_action,
            decision_id: None,
            flight_plan: if s.mode == "departure" {
                s.world.flight_plan.clone()
            } else {
                None
            },
        });
    }
}
async fn live_feed(app: App, mut provider: crate::opensky::OpenSky) {
    let interval = provider.poll_seconds();
    loop {
        {
            let s = app.inner.lock().await;
            if s.mode != "live" || !s.playing {
                drop(s);
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        }
        let result = provider.fetch(unix_now()).await;
        let wait = result
            .as_ref()
            .err()
            .and_then(|e| e.downcast_ref::<crate::opensky::RateLimit>())
            .map(|e| e.0)
            .unwrap_or(interval);
        let mut s = app.inner.lock().await;
        if s.mode == "live" && s.playing {
            match result {
                Ok(observations) => {
                    s.world.tracker.update(observations, unix_now());
                    s.status = format!("OpenSky updated · {}", s.configured_status);
                }
                Err(error) => {
                    tracing::warn!(error=%error,"OpenSky unavailable");
                    s.status =
                        "OpenSky unavailable or rate-limited · observations may be stale".into();
                }
            }
            app.emit(&s.snapshot());
        }
        drop(s);
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}
async fn schedule_feed(app: App, provider: crate::schedule::Schedule) {
    loop {
        {
            let s = app.inner.lock().await;
            if s.mode != "live" || !s.playing {
                drop(s);
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        }
        let result = provider.fetch(unix_now()).await;
        let mut s = app.inner.lock().await;
        if s.mode == "live" && s.playing {
            match result {
                Ok(board) => s.world.schedule = board,
                Err(error) => {
                    tracing::warn!(error=%error,"schedule unavailable");
                    s.world.schedule.status =
                        "Schedule unavailable · previous data may be stale".into();
                }
            }
            app.emit(&s.snapshot());
        }
        drop(s);
        tokio::time::sleep(Duration::from_secs(900)).await;
    }
}
fn clearance_active(s: &Sim, job: &Job, decision: &crate::clearance::Decision) -> bool {
    let common = s.mode == "departure"
        && s.playing
        && s.generation == job.generation
        && s.world.departure_id.as_deref() == Some(&decision.flight_id)
        && s.world.flight_plan.as_ref().is_some_and(|p| {
            p.id == decision.flight_plan_id
                && p.revision == decision.flight_plan_revision
                && p.flight_id == decision.flight_id
                && p.callsign == job.aircraft.observation.callsign
        });
    if !common {
        return false;
    }
    if decision.action == crate::clearance::Action::Land {
        s.world.landing_cleared_at.is_none()
            && s.world
                .flight_plan
                .as_ref()
                .and_then(|p| p.landing_plan.as_ref())
                .is_some_and(|p| {
                    p.id == decision.route_id && p.runway == s.package.manifest.radio.runway
                })
            && s.world
                .departure_frame
                .as_ref()
                .is_some_and(|f| f.phase == "awaiting landing clearance" && !f.runway_occupied)
    } else if decision.action == crate::clearance::Action::TaxiIn {
        s.world.arrival_taxi_cleared_at.is_none()
            && s.world
                .flight_plan
                .as_ref()
                .and_then(|p| p.arrival_taxi.as_ref())
                .is_some_and(|p| p.id == decision.route_id)
            && s.world.departure_frame.as_ref().is_some_and(|f| {
                f.phase == "awaiting arrival taxi"
                    && f.runway_occupied
                    && f.observation.on_ground == Some(true)
            })
    } else {
        s.world.departure_state.is_due(s.tick)
            && s.world
                .flight_plan
                .as_ref()
                .is_some_and(|p| p.ground_route_id.as_deref() == Some(decision.route_id.as_str()))
            && s.taxi_plan.as_ref().is_some_and(|p| {
                p.requires_ground_clearance()
                    && s.world
                        .ground_control
                        .needed(s.tick, p.pushback_ticks(s.departure_step_seconds))
                        == Some(decision.action)
            })
    }
}
async fn clearance_record(
    app: &App,
    job: &Job,
    decision: &crate::clearance::Decision,
    status: &str,
    result: serde_json::Value,
) -> bool {
    let mut s = app.inner.lock().await;
    let valid = clearance_active(&s, job, decision);
    if !valid && status == "requested" {
        return false;
    }
    let status = if valid { status } else { "cancelled" };
    if let Err(error) = app
        .store
        .clearance_decision(decision, s.tick, status, result)
        .await
    {
        tracing::error!(%error,"ground decision storage failed");
        if s.world.departure_id.as_deref() == Some(&decision.flight_id) {
            s.playing = false;
            s.status = "Clearance storage unavailable · simulation paused".into();
            app.emit(&s.snapshot());
        }
        return false;
    }
    valid
}
async fn clearance_exchange(app: &App, job: &Job, model: Option<&Model>, speech: Option<&Speech>) {
    use crate::clearance::{Action, Choice, Decision};
    let decision = {
        let s = app.inner.lock().await;
        let (Some(action), Some(flight_id), Some(pilot), Some(plan)) = (
            job.clearance_action,
            s.world.departure_id.as_ref(),
            s.world.pilot.as_ref(),
            s.taxi_plan.as_ref(),
        ) else {
            return;
        };
        let Some(flight_plan) = job.flight_plan.as_ref() else {
            return;
        };
        Decision {
            radio: flight_plan.radio.clone(),
            version: 1,
            flight_plan_id: flight_plan.id.clone(),
            flight_plan_revision: flight_plan.revision,
            id: uuid::Uuid::new_v4().to_string(),
            flight_id: flight_id.clone(),
            pilot_id: pilot.id.clone(),
            route_id: if action == Action::Land {
                let Some(landing) = flight_plan.landing_plan.as_ref() else {
                    return;
                };
                landing.id.clone()
            } else if action == Action::TaxiIn {
                let Some(arrival) = flight_plan.arrival_taxi.as_ref() else {
                    return;
                };
                arrival.id.clone()
            } else {
                plan.source()["route_id"].as_str().unwrap_or("").into()
            },
            action,
            requested_tick: s.tick,
            controller: if model.is_some() {
                "model"
            } else {
                "scripted_baseline"
            }
            .into(),
        }
    };
    let scoped_job = Job {
        decision_id: Some(decision.id.clone()),
        ..job.clone()
    };
    let job = &scoped_job;
    let callsign = &job.aircraft.observation.callsign;
    if !clearance_record(
        app,
        job,
        &decision,
        "requested",
        serde_json::json!({"request":decision.request(callsign)}),
    )
    .await
    {
        return;
    }
    if !publish(app, job, "pilot", &decision.request(callsign), speech).await {
        clearance_record(
            app,
            job,
            &decision,
            "cancelled",
            serde_json::json!({"reason":"request publication interrupted"}),
        )
        .await;
        return;
    }
    let controller = if let Some(model) = model {
        match model
            .clearance_reply(&decision, &job.aircraft, job.flight_plan.as_ref(), false)
            .await
            .and_then(|r| {
                r.validate(&decision, callsign, false)?;
                Ok(r)
            }) {
            Ok(r) => (r.choice, r.reason),
            Err(error) => {
                clearance_record(
                    app,
                    job,
                    &decision,
                    "rejected",
                    serde_json::json!({"stage":"controller","reason":error.to_string()}),
                )
                .await;
                return;
            }
        }
    } else {
        (
            Choice::Approve,
            "Explicit single-aircraft scripted movement policy".into(),
        )
    };
    if controller.0 == Choice::Hold {
        if clearance_record(
            app,
            job,
            &decision,
            "held",
            serde_json::json!({"reason":controller.1}),
        )
        .await
        {
            publish(app, job, "controller", &decision.hold(callsign), speech).await;
        }
        return;
    }
    if !clearance_record(
        app,
        job,
        &decision,
        "issued",
        serde_json::json!({"reason":controller.1,"instruction":decision.instruction(callsign)}),
    )
    .await
    {
        return;
    }
    if !publish(
        app,
        job,
        "controller",
        &decision.instruction(callsign),
        speech,
    )
    .await
    {
        clearance_record(
            app,
            job,
            &decision,
            "cancelled",
            serde_json::json!({"reason":"clearance publication interrupted"}),
        )
        .await;
        return;
    }
    let readback = if let Some(model) = model {
        match model
            .clearance_reply(&decision, &job.aircraft, job.flight_plan.as_ref(), true)
            .await
            .and_then(|r| {
                r.validate(&decision, callsign, true)?;
                Ok(r)
            }) {
            Ok(r) => (r.choice, r.reason),
            Err(error) => {
                clearance_record(
                    app,
                    job,
                    &decision,
                    "rejected",
                    serde_json::json!({"stage":"pilot_readback","reason":error.to_string()}),
                )
                .await;
                return;
            }
        }
    } else {
        (
            Choice::Readback,
            "Scripted pilot accepts exact assigned action and route".into(),
        )
    };
    if readback.0 == Choice::Unable {
        if clearance_record(
            app,
            job,
            &decision,
            "rejected",
            serde_json::json!({"stage":"pilot_readback","reason":readback.1}),
        )
        .await
        {
            publish(app, job, "pilot", &decision.unable(callsign), speech).await;
        }
        return;
    }
    if !clearance_record(
        app,
        job,
        &decision,
        "read_back",
        serde_json::json!({"reason":readback.1,"readback":decision.readback(callsign)}),
    )
    .await
    {
        return;
    }
    if !publish(app, job, "pilot", &decision.readback(callsign), speech).await {
        clearance_record(
            app,
            job,
            &decision,
            "cancelled",
            serde_json::json!({"reason":"readback publication interrupted"}),
        )
        .await;
        return;
    }
    let mut s = app.inner.lock().await;
    if !clearance_active(&s, job, &decision) {
        drop(s);
        clearance_record(
            app,
            job,
            &decision,
            "cancelled",
            serde_json::json!({"reason":"flight or phase changed before acceptance"}),
        )
        .await;
        return;
    }
    if decision.action == Action::Land {
        let result = serde_json::json!({"cleared_at":s.tick,"runway":s.package.manifest.radio.runway,"runway_reserved":true,"landing_route_id":decision.route_id,"scope":"simulated approach, touchdown and rollout only; runway remains occupied at stop"});
        if let Err(error) = app
            .store
            .clearance_decision(&decision, s.tick, "accepted", result)
            .await
        {
            tracing::error!(%error,"landing acceptance commit failed");
            s.playing = false;
            s.status = "Clearance storage unavailable · simulation paused".into();
            app.emit(&s.snapshot());
            return;
        }
        s.world.landing_cleared_at = Some(s.tick);
        s.status = s.configured_status.clone();
        app.emit(&s.snapshot());
        return;
    }
    if decision.action == Action::TaxiIn {
        let result = serde_json::json!({"cleared_at":s.tick,"route_id":decision.route_id,"destination_stand":s.package.manifest.radio.stand,"runway_remains_occupied_until_exit_complete":true,"scope":"assigned runway exit and taxi route only; no other runway entry or crossing"});
        if let Err(error) = app
            .store
            .clearance_decision(&decision, s.tick, "accepted", result)
            .await
        {
            tracing::error!(%error,"arrival taxi acceptance commit failed");
            s.playing = false;
            s.status = "Clearance storage unavailable · simulation paused".into();
            app.emit(&s.snapshot());
            return;
        }
        s.world.arrival_taxi_cleared_at = Some(s.tick);
        s.status = s.configured_status.clone();
        app.emit(&s.snapshot());
        return;
    }
    let plan = s.taxi_plan.as_ref().expect("validated ground plan");
    let next = s
        .world
        .ground_control
        .accept(
            decision.action,
            s.tick,
            plan.pushback_ticks(s.departure_step_seconds),
        )
        .expect("validated ground phase");
    let ready = if decision.action == Action::Taxi {
        let Some(ready) = s
            .tick
            .checked_add(plan.taxi_ticks(s.departure_step_seconds))
        else {
            return;
        };
        ready
    } else {
        u64::MAX
    };
    let result = serde_json::json!({"ground_state":next,"departure_ready_tick":if ready==u64::MAX {None} else {Some(ready)},"seconds_per_tick":s.departure_step_seconds,"scope":"simulation ground movement only; no runway-entry permission"});
    if let Err(error) = app
        .store
        .clearance_decision(&decision, s.tick, "accepted", result)
        .await
    {
        tracing::error!(%error,"ground clearance commit failed");
        s.playing = false;
        s.status = "Clearance storage unavailable · simulation paused".into();
        app.emit(&s.snapshot());
        return;
    }
    // The transaction above is the only boundary that releases ground motion.
    s.world.ground_control = next;
    if decision.action == Action::Taxi {
        s.world.departure_state =
            crate::kernel::DepartureState::with_ready_tick(s.departure_release_tick, ready)
                .expect("validated timing");
    }
    app.emit(&s.snapshot());
}

async fn radio_loop(
    app: App,
    mut jobs: mpsc::Receiver<Job>,
    model: Option<Model>,
    speech: Option<Speech>,
) {
    let spacing = Duration::from_secs(
        std::env::var("SHADOW_RADIO_INTERVAL_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(25)
            .min(600),
    );
    let mut next_exchange = Instant::now();
    let mut generation = None;
    while let Some(job) = jobs.recv().await {
        if generation != Some(job.generation) {
            generation = Some(job.generation);
            next_exchange = Instant::now();
        }
        if let Some(wait) = next_exchange.checked_duration_since(Instant::now()) {
            tokio::time::sleep(wait).await;
        }
        let now = Instant::now();
        if now.duration_since(job.created) > Duration::from_secs(30) {
            continue;
        }
        if !active(&app, &job).await {
            continue;
        }
        if job.clearance_action.is_some() {
            let policy = if job.clearance_action == Some(crate::clearance::Action::Land) {
                "SHADOW_TOWER_CONTROLLER"
            } else {
                "SHADOW_GROUND_CONTROLLER"
            };
            let scripted = std::env::var(policy).as_deref() == Ok("scripted");
            if scripted || model.is_some() {
                clearance_exchange(
                    &app,
                    &job,
                    if scripted { None } else { model.as_ref() },
                    speech.as_ref(),
                )
                .await;
            }
            next_exchange = Instant::now() + spacing;
            continue;
        }
        if matches!(job.agent_mode, crate::agents::AgentMode::Departure)
            && !takeoff_decision_needed(&*app.inner.lock().await)
        {
            continue;
        }
        let airport_id = { app.inner.lock().await.world.airport.icao.clone() };
        let scripted_tower = matches!(job.agent_mode, crate::agents::AgentMode::Departure)
            && std::env::var("SHADOW_TOWER_CONTROLLER").as_deref() == Ok("scripted");
        let controller_result = if scripted_tower {
            if job.aircraft.takeoff_cleared {
                continue;
            }
            let callsign = job.aircraft.observation.callsign.clone();
            let route_instruction = if job.flight_plan.as_ref().is_some_and(|p| p.circuit_enabled) {
                "Fly the planned simulated circuit after departure. "
            } else {
                ""
            };
            Ok(Some((
                callsign.clone(),
                format!(
                    "{callsign}, {route_instruction}runway {}, cleared for takeoff.",
                    job.flight_plan
                        .as_ref()
                        .expect("departure plan")
                        .planned_departure_runway
                ),
                Some(crate::agents::Instruction::Takeoff),
            )))
        } else if let Some(model) = model.as_ref() {
            model
                .speak(
                    &job.aircraft,
                    &job.traffic,
                    crate::agents::AgentContext {
                        airport: &airport_id,
                        flight_plan: job.flight_plan.as_ref(),
                        recent: &job.recent,
                        pilot: None,
                        runway_occupancy: job.runway_occupancy.as_deref(),
                    },
                    None,
                    false,
                    job.agent_mode,
                )
                .await
        } else {
            continue;
        };
        let (callsign, controller, instruction) = match controller_result {
            Ok(Some(t)) => t,
            Ok(None) => continue,
            Err(e) => {
                radio_error(&app, job.generation, &e.to_string()).await;
                continue;
            }
        };
        let Some(selected) = job
            .traffic
            .iter()
            .find(|a| a.observation.callsign == callsign)
            .cloned()
        else {
            continue;
        };
        let job = Job {
            aircraft: selected,
            ..job
        };
        if !active(&app, &job).await {
            continue;
        }
        if !publish(&app, &job, "controller", &controller, speech.as_ref()).await {
            continue;
        }
        if !active(&app, &job).await {
            continue;
        }
        let (pilot, pilot_recent) = {
            let s = app.inner.lock().await;
            if s.mode == "departure" && s.generation == job.generation {
                (
                    s.world.pilot.clone(),
                    s.world
                        .pilot_conversation
                        .iter()
                        .rev()
                        .take(6)
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            } else {
                (
                    None,
                    job.recent
                        .iter()
                        .filter(|t| t.callsign == job.aircraft.observation.callsign)
                        .cloned()
                        .collect(),
                )
            }
        };
        let pilot_result = if scripted_tower {
            let callsign = job.aircraft.observation.callsign.clone();
            let route_readback = if job.flight_plan.as_ref().is_some_and(|p| p.circuit_enabled) {
                "Planned simulated circuit, "
            } else {
                ""
            };
            Ok(Some((
                callsign.clone(),
                format!(
                    "{route_readback}runway {}, cleared for takeoff, {callsign}.",
                    job.flight_plan
                        .as_ref()
                        .expect("departure plan")
                        .planned_departure_runway
                ),
                None,
            )))
        } else if let Some(model) = model.as_ref() {
            model
                .speak(
                    &job.aircraft,
                    &job.traffic,
                    crate::agents::AgentContext {
                        airport: &airport_id,
                        flight_plan: job.flight_plan.as_ref(),
                        recent: &pilot_recent,
                        pilot: pilot.as_ref(),
                        runway_occupancy: job.runway_occupancy.as_deref(),
                    },
                    Some(&controller),
                    true,
                    job.agent_mode,
                )
                .await
        } else {
            continue;
        };
        match pilot_result {
            Ok(Some((_, t, _))) => {
                if !publish(&app, &job, "pilot", &t, speech.as_ref()).await {
                    continue;
                }
                if let Some(instruction) = instruction {
                    let mut s = app.inner.lock().await;
                    if matches!(instruction, crate::agents::Instruction::Takeoff)
                        && s.mode == "departure"
                        && s.playing
                        && s.generation == job.generation
                        && !s.world.departure_state.is_cleared()
                        && job.aircraft.observation.icao24 == "sim-departure-0"
                    {
                        let Ok((next_state, _event)) = s.world.departure_state.propose(
                            s.tick,
                            crate::kernel::DepartureAction::GrantTakeoffClearance,
                        ) else {
                            continue;
                        };
                        if let Some(id) = &s.world.departure_id {
                            if let Err(error) = app
                                .store
                                .event(
                                    id,
                                    s.tick,
                                    "takeoff_clearance_accepted",
                                    serde_json::json!({"runway":s.package.manifest.radio.runway,"source":"simulation", "controller":if scripted_tower {"scripted_baseline"} else {"model"},"airborne_route_id":job.flight_plan.as_ref().filter(|p|p.circuit_enabled).and_then(|p|p.airborne_route.as_ref()).map(|r|&r.id), "action": crate::kernel::RecordedAction { version: 1, tick: s.tick, action: crate::kernel::DepartureAction::GrantTakeoffClearance }}),
                                    None,
                                    None,
                                )
                                .await
                            {
                                tracing::error!(%error, "departure clearance event failed");
                                s.playing = false;
                                s.status = "Flight storage unavailable · simulation paused".into();
                                app.emit(&s.snapshot());
                                continue;
                            }
                        }
                        s.world.departure_state = next_state;
                        app.emit(&s.snapshot());
                    }
                    if s.mode == "simulation" && s.playing && s.generation == job.generation {
                        if let Some(index) = s.world.active_flights.iter().position(|f| {
                            f.arrival.observation().icao24 == job.aircraft.observation.icao24
                        }) {
                            let id = s.world.active_flights[index].id.clone();
                            let (kind, details, heading, altitude) = match instruction {
                                crate::agents::Instruction::Heading(h) => (
                                    "heading_assigned",
                                    serde_json::json!({"heading_deg_true":h}),
                                    Some(h),
                                    None,
                                ),
                                crate::agents::Instruction::Takeoff => (
                                    "takeoff_clearance_accepted",
                                    serde_json::json!({"runway":s.package.manifest.radio.runway, "source":"simulation"}),
                                    None,
                                    None,
                                ),
                                crate::agents::Instruction::Altitude(a) => (
                                    "altitude_assigned",
                                    serde_json::json!({"altitude_ft":a}),
                                    None,
                                    Some(a),
                                ),
                            };
                            if let Err(error) = app
                                .store
                                .event(&id, s.tick, kind, details, heading, altitude)
                                .await
                            {
                                tracing::error!(%error, "flight event failed");
                                s.playing = false;
                                s.status = "Flight storage unavailable · simulation paused".into();
                                app.emit(&s.snapshot());
                                continue;
                            }
                            match instruction {
                                crate::agents::Instruction::Heading(h) => {
                                    s.world.active_flights[index].arrival.set_heading(h)
                                }
                                crate::agents::Instruction::Altitude(a) => {
                                    s.world.active_flights[index].arrival.set_altitude(a)
                                }
                                crate::agents::Instruction::Takeoff => unreachable!(),
                            }
                            app.emit(&s.snapshot());
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(e) => radio_error(&app, job.generation, &e.to_string()).await,
        }
        next_exchange = Instant::now() + spacing;
    }
}
async fn cockpit_loop(
    app: App,
    mut jobs: mpsc::Receiver<CockpitJob>,
    model: Option<Model>,
    speech: Option<Speech>,
) {
    while let Some(job) = jobs.recv().await {
        let Some(model) = &model else { continue };
        {
            let s = app.inner.lock().await;
            if s.mode != "departure"
                || s.generation != job.generation
                || s.world.departure_id.as_deref() != Some(&job.flight_id)
            {
                continue;
            }
        }
        let text = match model
            .cockpit_speak(&job.aircraft, &job.pilot, &job.radio, &job.cockpit)
            .await
        {
            Ok(Some(text)) => text,
            Ok(None) => continue,
            Err(error) => {
                tracing::warn!(%error,"cockpit generation failed");
                continue;
            }
        };
        let id = uuid::Uuid::new_v4().to_string();
        let (audio_url, audio_status) = match &speech {
            Some(tts) => match tts.synthesize(&id, &text, true, false).await {
                Ok(url) => (Some(url), "ready"),
                Err(error) => {
                    tracing::warn!(%error,"cockpit speech failed");
                    (None, "unavailable")
                }
            },
            None => (None, "unconfigured"),
        };
        let mut s = app.inner.lock().await;
        if s.mode != "departure"
            || s.generation != job.generation
            || s.world.departure_id.as_deref() != Some(&job.flight_id)
        {
            continue;
        }
        let line = CockpitTransmission {
            id,
            flight_id: job.flight_id.clone(),
            pilot_id: job.pilot.id.clone(),
            callsign: job.aircraft.observation.callsign.clone(),
            event: "initial climb".into(),
            text,
            audio_url,
            audio_status: audio_status.into(),
        };
        let details = match serde_json::to_value(&line) {
            Ok(v) => v,
            Err(error) => {
                tracing::warn!(%error,"cockpit serialization failed");
                continue;
            }
        };
        if let Err(error) = app
            .store
            .event(
                &job.flight_id,
                s.tick,
                "cockpit_transmission",
                details,
                None,
                None,
            )
            .await
        {
            tracing::error!(%error,"cockpit history failed");
            s.playing = false;
            s.status = "Flight storage unavailable · simulation paused".into();
            app.emit(&s.snapshot());
            continue;
        }
        s.world.cockpit_conversation.push(line);
        if s.world.cockpit_conversation.len() > 100 {
            s.world.cockpit_conversation.remove(0);
        }
        let snapshot = s.snapshot();
        if !s.playing {
            if let Some(last) = s.frames.last_mut() {
                *last = snapshot.clone();
            }
        }
        drop(s);
        app.emit(&snapshot);
    }
}
async fn active(app: &App, job: &Job) -> bool {
    let s = app.inner.lock().await;
    s.mode != "replay"
        && s.mode != "broadcast_wait"
        && s.generation == job.generation
        && s.playing
        && (if s.mode == "replay_ai" {
            s.snapshot().aircraft
        } else {
            s.world.tracker.aircraft()
        })
        .iter()
        .any(|a| a.observation.icao24 == job.aircraft.observation.icao24)
        && (s.mode == "replay_ai"
            || job.aircraft.observation.source != "opensky"
            || unix_now().saturating_sub(job.aircraft.observation.observed_at) <= 90)
}
async fn radio_error(app: &App, generation: u64, error: &str) {
    tracing::warn!(error=%error,"simulated radio unavailable");
    let mut s = app.inner.lock().await;
    if s.generation == generation && s.mode != "replay" {
        s.status = "AI radio unavailable · check server configuration".into();
    }
}
async fn publish(app: &App, job: &Job, speaker: &str, text: &str, speech: Option<&Speech>) -> bool {
    let id = uuid::Uuid::new_v4().to_string();
    let (audio_url, audio_status) = match speech {
        Some(tts) => match tts.synthesize(&id, text, speaker == "pilot", true).await {
            Ok(url) => (Some(url), "ready"),
            Err(e) => {
                tracing::warn!(error=%e,"speech unavailable");
                (None, "unavailable")
            }
        },
        None => (None, "unconfigured"),
    };
    let mut s = app.inner.lock().await;
    if s.generation != job.generation
        || s.mode == "replay"
        || !s.playing
        || (s.mode == "simulation"
            && !s
                .world
                .active_flights
                .iter()
                .any(|f| f.arrival.observation().icao24 == job.aircraft.observation.icao24))
    {
        return false;
    }
    if s.mode == "departure" {
        if let Some(flight_id) = &s.world.departure_id {
            if let Err(error) = app.store.event(flight_id, s.tick, "radio_transmission", serde_json::json!({"id":id,"speaker":speaker,"callsign":job.aircraft.observation.callsign,"text":text,"audio_url":audio_url,"audio_status":audio_status,"ground_decision_id":if matches!(job.clearance_action,Some(crate::clearance::Action::Land|crate::clearance::Action::TaxiIn)) {None} else {job.decision_id.as_ref()},"landing_decision_id":if job.clearance_action==Some(crate::clearance::Action::Land) {job.decision_id.as_ref()} else {None},"arrival_taxi_decision_id":if job.clearance_action==Some(crate::clearance::Action::TaxiIn) {job.decision_id.as_ref()} else {None}}), None, None).await {
                tracing::error!(%error, "departure radio event failed"); s.playing=false; s.status="Flight storage unavailable · simulation paused".into(); app.emit(&s.snapshot()); return false;
            }
        }
    }
    if s.mode == "simulation" {
        if let Some(flight_id) = s
            .world
            .active_flights
            .iter()
            .find(|f| f.arrival.observation().icao24 == job.aircraft.observation.icao24)
            .map(|f| f.id.clone())
        {
            if let Err(error) = app.store.event(&flight_id, s.tick, "radio_transmission", serde_json::json!({"id":id,"speaker":speaker,"callsign":job.aircraft.observation.callsign,"text":text,"audio_url":audio_url,"audio_status":audio_status,"ground_decision_id":if matches!(job.clearance_action,Some(crate::clearance::Action::Land|crate::clearance::Action::TaxiIn)) {None} else {job.decision_id.as_ref()},"landing_decision_id":if job.clearance_action==Some(crate::clearance::Action::Land) {job.decision_id.as_ref()} else {None},"arrival_taxi_decision_id":if job.clearance_action==Some(crate::clearance::Action::TaxiIn) {job.decision_id.as_ref()} else {None}}), None, None).await {
                tracing::error!(%error, "flight event failed");
                s.playing = false;
                s.status = "Flight storage unavailable · simulation paused".into();
                app.emit(&s.snapshot());
                return false;
            }
        }
    }
    let transmission = Transmission {
        id,
        speaker: speaker.into(),
        callsign: job.aircraft.observation.callsign.clone(),
        text: text.into(),
        audio_url,
        audio_status: audio_status.into(),
    };
    if s.mode == "departure" {
        s.world.pilot_conversation.push(transmission.clone());
        if s.world.pilot_conversation.len() > 100 {
            s.world.pilot_conversation.remove(0);
        }
    }
    s.transmissions.push(transmission);
    if s.transmissions.len() > 30 {
        s.transmissions.remove(0);
    }
    let snapshot = s.snapshot();
    drop(s);
    app.emit(&snapshot);
    true
}
async fn flights(State(app): State<App>) -> impl IntoResponse {
    match app.store.list().await {
        Ok(flights) => axum::Json(flights).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn flight_progress(State(app): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    match app.store.departure_progress(&id).await {
        Ok(Some(progress)) => axum::Json(progress).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, "Flight not found").into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read flight progress",
        )
            .into_response(),
    }
}
async fn flight_events(State(app): State<App>, Path(id): Path<String>) -> impl IntoResponse {
    match app.store.events(&id).await {
        Ok(Some(events)) => axum::Json(events).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn index(State(app): State<App>) -> impl IntoResponse {
    let airport = app.inner.lock().await.world.airport.clone();
    match (Page {
        airport,
        view_only: app.view_only,
    })
    .render()
    {
        Ok(page) => Html(page).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
async fn state(State(app): State<App>) -> impl IntoResponse {
    let s = app.inner.lock().await;
    axum::Json(serde_json::json!({"airport":s.world.airport,"snapshot":s.snapshot()}))
}
async fn stream(
    State(app): State<App>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(app.events.subscribe())
        .filter_map(|item| item.ok())
        .map(|s| Ok(Event::default().data(s)));
    Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}
async fn reset_sim(app: &App, s: &mut Sim, command: &str) -> Result<(), axum::response::Response> {
    let (target_mode, use_openap) = match crate::scenario::Selection::from_command(command) {
        Some(crate::scenario::Selection::Original) => {
            (s.original_mode.clone(), s.original_uses_openap)
        }
        Some(crate::scenario::Selection::ScriptedDeparture) => ("departure".to_owned(), false),
        Some(crate::scenario::Selection::OpenapDeparture) if s.openap_departure.is_some() => {
            ("departure".to_owned(), true)
        }
        Some(crate::scenario::Selection::OpenapDeparture) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "OpenAP data is not configured. Set SHADOW_OPENAP_DATA_DIR and restart.",
            )
                .into_response())
        }
        None => (s.source_mode.clone(), s.departure_uses_openap),
    };
    let new_arrival = crate::simulation::Arrival::new();
    let flight_id = if target_mode == "simulation" {
        let id = uuid::Uuid::new_v4().to_string();
        if app
            .store
            .create(
                &id,
                new_arrival.observation(),
                Some(crate::scenario::ARRIVALS[0]),
            )
            .await
            .is_err()
        {
            return Err(
                (StatusCode::INTERNAL_SERVER_ERROR, "Could not create flight").into_response(),
            );
        }
        Some(id)
    } else {
        None
    };
    let (departure_id, pilot, flight_plan) = if target_mode == "departure" {
        let id = uuid::Uuid::new_v4().to_string();
        let mut frame = s.taxi_plan.as_ref().map_or_else(
            || crate::departure::frame(&s.package.runway, 0),
            |plan| plan.frame(0, 0),
        );
        s.package.identify(&mut frame);
        let pilot = crate::world::PilotIdentity {
            id: uuid::Uuid::new_v4().to_string(),
            flight_id: id.clone(),
        };
        let plan = match app
            .store
            .create_departure(
                &id,
                &frame.observation,
                &pilot.id,
                s.openap_departure
                    .as_ref()
                    .filter(|_| use_openap)
                    .map_or(crate::departure::TrajectorySource::Scripted, |profile| {
                        profile.source()
                    }),
                crate::flight_plan::DepartureTiming {
                    package: s.package.clone(),
                    arrival_taxi_enabled: s.arrival_taxi_enabled,
                    landing_enabled: s.landing_enabled,
                    circuit_enabled: s.circuit_enabled,
                    seconds_per_tick: s.departure_step_seconds,
                    release_tick: s.departure_release_tick,
                    ready_tick: s.departure_ready_tick,
                    ground_route: s.taxi_plan.as_ref().map(|p| p.source()),
                },
            )
            .await
        {
            Ok(plan) => plan,
            Err(_) => {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not create departure",
                )
                    .into_response())
            }
        };
        (Some(id), Some(pilot), Some(plan))
    } else {
        (None, None, None)
    };
    s.world.airport = s.package.airport.clone();
    if let Some(taxi) = &s.taxi_plan {
        s.world.airport.taxi_trace = Some(taxi.source());
    }
    s.world.flight_plan = flight_plan;
    s.world.pilot = pilot;
    s.world.pilot_conversation.clear();
    s.world.cockpit_conversation.clear();
    s.world.departure_id = departure_id;
    s.world.departure_frame = None;
    s.world.departure_progress = Default::default();
    s.world.circuit_started_tick = None;
    s.world.landing_cleared_at = None;
    s.world.arrival_taxi_cleared_at = None;
    s.world.ground_control = crate::clearance::State::default();
    s.world.departure_state = crate::kernel::DepartureState::with_ready_tick(
        s.departure_release_tick,
        s.departure_ready_tick,
    )
    .expect("validated departure timing");
    if target_mode == "departure" {
        s.world.schedule = crate::scenario::departure_board(
            "scheduled",
            s.departure_release_tick,
            &s.package.manifest,
        );
    }
    s.world.active_flights = flight_id
        .map(|id| {
            vec![crate::world::ActiveFlight {
                id,
                plan_index: 0,
                started: 0,
                arrival: new_arrival,
            }]
        })
        .unwrap_or_default();
    s.next_plan = if target_mode == "simulation" { 1 } else { 0 };
    if target_mode == "simulation" {
        s.world.schedule = crate::scenario::board(1, &[0]);
    }
    s.turnaround_remaining = None;
    s.generation += 1;
    s.tick = 0;
    s.source_mode = target_mode.clone();
    s.departure_uses_openap = use_openap;
    s.mode = target_mode;
    s.world.tracker = Tracker::with_max_age(s.live_max_age, &s.world.airport);
    s.transmissions.clear();
    s.frames.clear();
    s.playing = true;
    s.status = s.configured_status.clone();
    Ok(())
}
async fn control(State(app): State<App>, Path(command): Path<String>) -> impl IntoResponse {
    if app.view_only {
        return (StatusCode::FORBIDDEN, "This airport is view-only.").into_response();
    }
    if app.inner.lock().await.broadcast_program.is_some()
        && !matches!(command.as_str(), "start" | "pause")
    {
        return (StatusCode::CONFLICT, "Scheduled replay owns this session; disable it before changing scenarios or recordings.").into_response();
    }
    match command.as_str() {
        "start" => {
            let mut s = app.inner.lock().await;
            s.playing = true;
        }
        "pause" => {
            let mut s = app.inner.lock().await;
            s.playing = false;
        }
        "reset" | "scenario-original" | "scenario-scripted" | "scenario-openap" => {
            let mut s = app.inner.lock().await;
            if let Err(response) = reset_sim(&app, &mut s, &command).await {
                return response;
            }
        }
        "save" => {
            let (recording, filename) = {
                let s = app.inner.lock().await;
                (
                    Recording {
                        version: 1,
                        airport: s.world.airport.clone(),
                        frames: s.frames.clone(),
                    },
                    if s.mode == "replay_ai" {
                        "derived-session.json"
                    } else {
                        "session.json"
                    },
                )
            };
            if recording.frames.is_empty() {
                return (StatusCode::BAD_REQUEST, "Nothing to save").into_response();
            }
            let bytes = match serde_json::to_vec(&recording) {
                Ok(v) => v,
                Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            };
            if tokio::fs::write(app.data.join(filename), bytes)
                .await
                .is_err()
            {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
        "replay" | "imagine" => {
            match tokio::fs::metadata(app.data.join("session.json")).await {
                Ok(m) if m.len() <= 20_000_000 => {}
                _ => return (StatusCode::NOT_FOUND, "No saved session").into_response(),
            }
            let bytes = match tokio::fs::read(app.data.join("session.json")).await {
                Ok(v) if v.len() <= 20_000_000 => v,
                _ => return (StatusCode::NOT_FOUND, "No saved session").into_response(),
            };
            let record: Recording = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(_) => return StatusCode::BAD_REQUEST.into_response(),
            };
            if record.version != 1
                || record.frames.is_empty()
                || record.frames.len() > 3600
                || crate::airport_package::validate_airport(&record.airport).is_err()
            {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let mut s = app.inner.lock().await;
            if record.airport.icao != s.package.airport.icao {
                return (
                    StatusCode::BAD_REQUEST,
                    "Recording belongs to another airport",
                )
                    .into_response();
            }
            s.generation += 1;
            s.turnaround_remaining = None;
            s.replay = record.frames;
            s.replay_index = 0;
            s.world.airport = record.airport;
            s.mode = if command == "imagine" {
                "replay_ai"
            } else {
                "replay"
            }
            .into();
            s.frames.clear();
            s.transmissions.clear();
            s.status = if command == "imagine" {
                format!("Recorded traffic · {}", s.configured_status)
            } else {
                "Exact recorded replay".into()
            };
            s.playing = true;
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    }
    let snapshot = app.inner.lock().await.snapshot();
    app.emit(&snapshot);
    StatusCode::NO_CONTENT.into_response()
}
pub fn router(app: App) -> Router {
    let audio = app.data.join("audio");
    Router::new()
        .route("/", get(index))
        .route("/state", get(state))
        .route("/flights", get(flights))
        .route("/flights/{id}/events", get(flight_events))
        .route("/flights/{id}/progress", get(flight_progress))
        .route("/events", get(stream))
        .route("/control/{command}", post(control))
        .nest_service("/static", ServeDir::new("web"))
        .nest_service("/audio", ServeDir::new(audio))
        .with_state(app)
}
