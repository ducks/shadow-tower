//! One server-owned, bounded controller run. Reads never create model jobs.
use crate::mapped_view;
use askama::Template;
use axum::{response::Html, routing::get, Json, Router};
use serde_json::{json, Value};
use shadow_tower::{
    operations::Journal, operations_benchmark::run_observed, operations_controller::Controller,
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
            | "storage_error"
    ));
    frame
}

pub fn router() -> anyhow::Result<Router> {
    anyhow::ensure!(
        std::env::var_os("SHADOW_MAP_JOURNAL").is_none(),
        "live mode cannot load a replay journal"
    );
    let geometry = Arc::new(mapped_view::geometry()?);
    anyhow::ensure!(geometry.scenario.surface.is_none(), "segmented surface supports bounded CLI model trials and recorded map playback; live checkpoint pacing is not enabled");
    let controller = Controller::from_env()?;
    let model = controller.model.clone();
    let max_calls: usize = std::env::var("SHADOW_MAP_MAX_CALLS")
        .unwrap_or_else(|_| "24".into())
        .parse()?;
    anyhow::ensure!((1..=100).contains(&max_calls), "call limit must be 1..=100");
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
    let initial_frame = mapped_view::frames(&geometry, &initial, "Live agent schedule")?.remove(0);
    checkpoint(
        &directory,
        &json!({"version":1,"phase":"starting","agent_journal":initial,"exchanges":[],"provider":{"model":model,"max_tokens":controller.max_tokens,"temperature":0,"responses":[]},"instruction":shadow_tower::operations_benchmark::INSTRUCTION}),
    )?;
    let published = Arc::new(RwLock::new(Published {
        snapshot: live_frame(initial_frame, "starting", &model, 0, max_calls),
        journal: initial,
    }));
    let airport = geometry.package.airport.clone();
    let page = Page {
        view_only: true,
        airport: airport.clone(),
    }
    .render()?;
    let task_published = published.clone();
    tokio::spawn(async move {
        let responses = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let request_audit = responses.clone();
        let observer_audit = responses.clone();
        let observer_directory = directory.clone();
        let observer_geometry = geometry.clone();
        let observer_published = task_published.clone();
        let observer_model = model.clone();
        let tokens = controller.max_tokens;
        let result=run_observed(geometry.scenario.clone(),geometry.config.horizon,max_calls,
            move|observation|{let controller=controller.clone();let audit=request_audit.clone();async move{
                let response=controller.complete(observation).await?;
                audit.lock().unwrap().push(response.clone());
                Controller::reply(&response)
            }},
            move|journal,exchanges,phase|{
                let published=observer_published.clone();let geometry=observer_geometry.clone();
                let directory=observer_directory.clone();let audit=observer_audit.clone();let model=observer_model.clone();
                async move {
                    let evidence=json!({"version":1,"phase":phase,"agent_journal":journal,"exchanges":exchanges,
                        "instruction":shadow_tower::operations_benchmark::INSTRUCTION,
                        "provider":{"model":model,"max_tokens":tokens,"temperature":0,"responses":*audit.lock().unwrap()}});
                    checkpoint(&directory,&evidence)?;
                    let frames=mapped_view::frames(&geometry,&journal,"Live agent schedule")?;
                    let last=frames.len()-1;
                    let previous=published.read().await.snapshot["tick"].as_u64().unwrap() as usize;
                    let step=geometry.config.seconds_per_frame as usize;
                    let mut tick=previous;
                    while tick<last {
                        let next=(tick+step).min(last);
                        tokio::time::sleep(Duration::from_secs_f64(geometry.config.frame_ms as f64/1000.*(next-tick) as f64/step as f64)).await;
                        tick=next;
                        let frame=live_frame(frames[tick].clone(),"advancing",&model,exchanges.len(),max_calls);
                        let mut state=published.write().await;state.snapshot=frame;
                        // Publish only evidence already persisted above.
                        state.journal=journal.clone();
                    }
                    let mut state=published.write().await;
                    state.snapshot=live_frame(frames[last].clone(),phase,&model,exchanges.len(),max_calls);
                    state.journal=journal;
                    Ok(())
                }
            }).await;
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
    });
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
