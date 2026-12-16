//! One server-owned, bounded controller run. Reads never create model jobs.
use crate::mapped_view;
use askama::Template;
use axum::{response::Html, routing::get, Json, Router};
use serde_json::{json, Value};
use shadow_tower::{
    operations::{Attempt, Journal},
    operations_benchmark::{instruction_for, run_observed, Exchange},
    operations_controller::Controller,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::RwLock;
use tower_http::services::ServeDir;

#[derive(Template)]
#[template(path = "index.html")]
struct Page {
    view_only: bool,
    airport: crate::domain::Airport,
}
#[derive(Clone)]
struct Published {
    snapshot: Value,
    journal: Journal,
}

/// Atomic replacement within a directory created exclusively for this run.
fn checkpoint(directory: &Path, value: &Value) -> anyhow::Result<()> {
    use std::io::Write;
    let temporary = directory.join("checkpoint.tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    std::fs::rename(temporary, directory.join("checkpoint.json"))?;
    std::fs::File::open(directory)?.sync_all()?;
    Ok(())
}
fn live_frame(mut frame: Value, phase: &str, model: &str, calls: usize, max_calls: usize) -> Value {
    frame.as_object_mut().unwrap().remove("map_playback");
    frame["map_live"] = json!({"phase":phase,"model":model,"calls":calls,"max_calls":max_calls});
    frame["playing"] = json!(!matches!(
        phase,
        "complete"
            | "provider_error"
            | "invalid_reply"
            | "call_limit"
            | "horizon"
            | "resource_deadlock"
            | "observation_limit"
            | "storage_error"
    ));
    frame
}

/// Only new evidence is written per update, avoiding quadratic full-history
/// rewrites. A newline and sync mark a complete durable batch. A failed append
/// stops the run; no retry can append after a partial batch.
struct Recorder {
    path: PathBuf,
    sequence: usize,
    attempts: usize,
    exchanges: usize,
    responses: usize,
}
impl Recorder {
    fn new(directory: &Path) -> anyhow::Result<Self> {
        let path = directory.join("progress.jsonl");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?
            .sync_all()?;
        Ok(Self {
            path,
            sequence: 0,
            attempts: 0,
            exchanges: 0,
            responses: 0,
        })
    }
    fn append(
        &mut self,
        journal: &Journal,
        exchanges: &[Exchange],
        responses: &[Value],
        phase: &str,
    ) -> anyhow::Result<()> {
        use std::io::Write;
        anyhow::ensure!(
            journal.attempts.len() >= self.attempts
                && exchanges.len() >= self.exchanges
                && responses.len() >= self.responses,
            "live history went backwards"
        );
        let batch = json!({"version":1,"sequence":self.sequence,"phase":phase,
            "attempt_offset":self.attempts,"exchange_offset":self.exchanges,"response_offset":self.responses,
            "attempts":&journal.attempts[self.attempts..],"exchanges":&exchanges[self.exchanges..],"responses":&responses[self.responses..]});
        let mut bytes = serde_json::to_vec(&batch)?;
        bytes.push(b'\n');
        let mut file = std::fs::OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        self.sequence += 1;
        self.attempts = journal.attempts.len();
        self.exchanges = exchanges.len();
        self.responses = responses.len();
        Ok(())
    }
}

#[derive(Clone)]
enum LiveController {
    Model(Controller),
    Scripted,
}
impl LiveController {
    fn from_env(instruction: &'static str) -> anyhow::Result<Self> {
        match std::env::var("SHADOW_MAP_CONTROLLER")
            .as_deref()
            .unwrap_or("model")
        {
            "model" => Ok(Self::Model(
                Controller::from_env()?.with_instruction(instruction),
            )),
            "scripted" => Ok(Self::Scripted),
            _ => anyhow::bail!("SHADOW_MAP_CONTROLLER must be model or scripted"),
        }
    }
    fn name(&self) -> &str {
        match self {
            Self::Model(c) => &c.model,
            Self::Scripted => "scripted-first-available",
        }
    }
    fn max_tokens(&self) -> Option<u32> {
        match self {
            Self::Model(c) => Some(c.max_tokens),
            Self::Scripted => None,
        }
    }
    async fn decide(
        &self,
        observation: Value,
        audit: Arc<std::sync::Mutex<Vec<Value>>>,
    ) -> anyhow::Result<String> {
        match self {
            Self::Model(controller) => {
                let response = controller.complete(observation).await?;
                audit.lock().unwrap().push(response.clone());
                Controller::reply(&response)
            }
            Self::Scripted => {
                let requests = observation["pending_requests"]
                    .as_array()
                    .expect("engine requests");
                let checks = observation["clearance_checks"].as_array();
                let order = if let Some(checks) = checks {
                    requests
                        .iter()
                        .enumerate()
                        .position(|(i, r)| {
                            r["permission"] != "hold" && checks[i]["allowed"] == true
                        })
                        .into_iter()
                        .collect::<Vec<_>>()
                } else {
                    // Coarse observations have no preflight checks. Submit the
                    // stable-order baseline batch; the engine rejects conflicts.
                    (0..requests.len()).collect()
                };
                Ok(json!({"order":order,"reason":"Scripted stable-order controller"}).to_string())
            }
        }
    }
}

struct Publisher {
    recorder: Recorder,
    cursor: mapped_view::FrameCursor,
    geometry: Arc<crate::mapped_operations::Geometry>,
    published: Arc<RwLock<Published>>,
    model: String,
    max_calls: usize,
}
impl Publisher {
    async fn publish(
        &mut self,
        journal: Journal,
        exchanges: Vec<Exchange>,
        responses: Vec<Value>,
        phase: &str,
    ) -> anyhow::Result<()> {
        let geometry = &self.geometry;
        let published = &self.published;
        let model = &self.model;
        let max_calls = self.max_calls;
        // A second observer call with no decisions has no new state to publish.
        if phase == "decisions_applied"
            && self.recorder.attempts == journal.attempts.len()
            && self.recorder.exchanges == exchanges.len()
        {
            return Ok(());
        }
        self.recorder
            .append(&journal, &exchanges, &responses, phase)?;
        let last = journal
            .attempts
            .last()
            .map(|a| match a {
                Attempt::Accepted { record } => record.tick,
                Attempt::Held { tick, .. } => *tick,
            })
            .unwrap_or(0);
        let mut tick = published.read().await.snapshot["tick"].as_u64().unwrap();
        let step = geometry.config.seconds_per_frame;
        while tick < last {
            let next = (tick + step).min(last);
            tokio::time::sleep(Duration::from_secs_f64(
                geometry.config.frame_ms as f64 / 1000. * (next - tick) as f64 / step as f64,
            ))
            .await;
            tick = next;
            if tick == last {
                break;
            }
            self.cursor.apply_through(&journal, tick)?;
            let frame =
                self.cursor
                    .frame(geometry, tick, "Live controller schedule", last, false)?;
            let mut state = published.write().await;
            state.snapshot = live_frame(frame, "advancing", model, exchanges.len(), max_calls);
            state.journal = journal.clone();
        }
        self.cursor.apply_through(&journal, last)?;
        let frame = self
            .cursor
            .frame(geometry, last, "Live controller schedule", last, false)?;
        let mut state = published.write().await;
        state.snapshot = live_frame(frame, phase, model, exchanges.len(), max_calls);
        state.journal = journal;
        Ok(())
    }
}

pub fn router() -> anyhow::Result<Router> {
    anyhow::ensure!(
        std::env::var_os("SHADOW_MAP_JOURNAL").is_none(),
        "live mode cannot load a replay journal"
    );
    let geometry = Arc::new(mapped_view::geometry()?);
    let instruction = instruction_for(&geometry.scenario);
    let controller = LiveController::from_env(instruction)?;
    let model = controller.name().to_owned();
    let tokens = controller.max_tokens();
    let max_calls: usize = std::env::var("SHADOW_MAP_MAX_CALLS")
        .unwrap_or_else(|_| "64".into())
        .parse()?;
    anyhow::ensure!((1..=100).contains(&max_calls), "call limit must be 1..=100");
    let catalog = if geometry.scenario.surface.is_some() {
        Some(shadow_tower::controller_actions::Catalog::from_env()?)
    } else {
        None
    };
    let directory = PathBuf::from(
        std::env::var_os("SHADOW_MAP_RUN_DIR")
            .ok_or_else(|| anyhow::anyhow!("live mode requires a new SHADOW_MAP_RUN_DIR"))?,
    );
    std::fs::create_dir(&directory)?;
    let initial = Journal {
        version: 1,
        scenario: geometry.scenario.clone(),
        attempts: vec![],
    };
    let cursor = mapped_view::FrameCursor::new(&geometry)?;
    let initial_frame = cursor.frame(&geometry, 0, "Live controller schedule", 0, false)?;
    let recorder = Recorder::new(&directory)?;
    checkpoint(
        &directory,
        &json!({"version":2,"phase":"starting","agent_journal":initial,"exchanges":[],
        "action_catalog":catalog,"instruction":instruction,"until":geometry.config.horizon,"max_calls":max_calls,
        "pacing":{"seconds_per_frame":geometry.config.seconds_per_frame,"frame_ms":geometry.config.frame_ms},
        "provider":{"model":model,"max_tokens":tokens,"temperature":0,"responses":[]}}),
    )?;
    let published = Arc::new(RwLock::new(Published {
        snapshot: live_frame(initial_frame, "starting", &model, 0, max_calls),
        journal: initial,
    }));
    let publisher = Arc::new(tokio::sync::Mutex::new(Publisher {
        recorder,
        cursor,
        geometry: geometry.clone(),
        published: published.clone(),
        model: model.clone(),
        max_calls,
    }));
    let airport = geometry.package.airport.clone();
    let page = Page {
        view_only: true,
        airport: airport.clone(),
    }
    .render()?;
    let task_published = published.clone();
    // Baseline generation, replay verification and fsync are synchronous. Keep
    // them off the HTTP executor so reads stay responsive during those phases.
    let worker_runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new().name("live-operations".into()).spawn(move || worker_runtime.block_on(async move {
        let responses = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let request_audit = responses.clone();
        let observer_audit = responses.clone();
        let result = run_observed(
            geometry.scenario.clone(),
            geometry.config.horizon,
            max_calls,
            move |observation| {
                let controller = controller.clone();
                let audit = request_audit.clone();
                async move { controller.decide(observation, audit).await }
            },
            move |journal, exchanges, phase| {
                let publisher = publisher.clone();
                let responses = observer_audit.lock().unwrap().clone();
                async move {
                    publisher
                        .lock()
                        .await
                        .publish(journal, exchanges, responses, phase)
                        .await
                }
            },
        )
        .await;
        match result {
            Ok(result) => {
                let phase = result.stop_reason.clone();
                let calls = result.exchanges.len();
                let artifact = json!({"benchmark":result,"provider":{"model":model,"max_tokens":tokens,"temperature":0,"responses":*responses.lock().unwrap()}});
                let phase = if checkpoint(&directory, &artifact).is_ok() {
                    phase
                } else {
                    "storage_error".into()
                };
                let mut state = task_published.write().await;
                state.snapshot =
                    live_frame(state.snapshot.clone(), &phase, &model, calls, max_calls);
            }
            Err(error) => {
                tracing::error!(%error,"live operations stopped before publication");
                let mut state = task_published.write().await;
                let calls = state.snapshot["map_live"]["calls"].as_u64().unwrap_or(0) as usize;
                state.snapshot = live_frame(
                    state.snapshot.clone(),
                    "storage_error",
                    &model,
                    calls,
                    max_calls,
                );
            }
        }
    }))?;
    let state = published.clone();
    let journal = published;
    Ok(
        Router::new()
            .route(
                "/",
                get(move || {
                    let page = page.clone();
                    async move { Html(page) }
                }),
            )
            .route(
                "/state",
                get(move || {
                    let state = state.clone();
                    let airport = airport.clone();
                    async move {
                        Json(json!({"airport":airport,"snapshot":state.read().await.snapshot}))
                    }
                }),
            )
            .route(
                "/operations/journal",
                get(move || {
                    let state = journal.clone();
                    async move { Json(state.read().await.journal.clone()) }
                }),
            )
            .nest_service("/static", ServeDir::new("web")),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_terminal_states_stop_the_live_clock() {
        for phase in [
            "complete",
            "provider_error",
            "invalid_reply",
            "call_limit",
            "horizon",
            "storage_error",
            "resource_deadlock",
            "observation_limit",
        ] {
            assert_eq!(live_frame(json!({}), phase, "test", 0, 1)["playing"], false);
        }
    }

    #[test]
    fn recorder_appends_only_new_records_and_stops_on_write_failure() {
        let path = std::env::temp_dir().join(format!("shadow-stream-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        let mut recorder = Recorder::new(&path).unwrap();
        let scenario =
            serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
        let (_, mut journal) = shadow_tower::operations::run_resource_aware(scenario, 0).unwrap();
        recorder.append(&journal, &[], &[], "advancing").unwrap();
        recorder
            .append(&journal, &[], &[], "awaiting_model")
            .unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(&recorder.path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            lines[0]["attempts"].as_array().unwrap().len(),
            journal.attempts.len()
        );
        assert_eq!(lines[1]["attempts"], json!([]));
        assert_eq!(lines[1]["sequence"], 1);
        let before = recorder.attempts;
        journal.attempts.push(journal.attempts[0].clone());
        std::fs::remove_file(&recorder.path).unwrap();
        std::fs::create_dir(&recorder.path).unwrap();
        assert!(recorder.append(&journal, &[], &[], "advancing").is_err());
        assert_eq!(recorder.attempts, before);
        assert_eq!(recorder.sequence, 2);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn durable_checkpoint_replaces_only_after_successful_write() {
        let path = std::env::temp_dir().join(format!("shadow-live-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        checkpoint(&path, &json!({"revision":1})).unwrap();
        std::fs::write(path.join("checkpoint.tmp"), "blocked").unwrap();
        assert!(checkpoint(&path, &json!({"revision":2})).is_err());
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(path.join("checkpoint.json")).unwrap())
                .unwrap()["revision"],
            1
        );
        std::fs::remove_dir_all(path).unwrap();
    }
}
