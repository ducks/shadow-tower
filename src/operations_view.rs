//! Read-only inspection of the deterministic operations journal.
use axum::{response::Html, routing::get, Json, Router};
use serde::Serialize;
use shadow_sim_core::Simulation;
use shadow_tower::operations::{run_scripted, AirportModel, Attempt, Journal, Scenario, State};
use std::sync::Arc;
use tower_http::services::ServeDir;

#[derive(Clone, Serialize)]
struct Checkpoint {
    tick: u64,
    state: State,
    attempts_end: usize,
}
#[derive(Clone, Serialize)]
struct Experiment {
    complete: bool,
    end_tick: u64,
    checkpoints: Vec<Checkpoint>,
    journal: Journal,
}

fn experiment(scenario: Scenario, until: u64) -> anyhow::Result<Experiment> {
    anyhow::ensure!(
        until <= 10_000,
        "operations horizon must be 0..=10000 ticks"
    );
    anyhow::ensure!(
        scenario.flights.len() <= 32,
        "operations viewer supports at most 32 flights"
    );
    let initial = State::from_scenario(&scenario)
        .map_err(|e| anyhow::anyhow!("invalid operations scenario: {e:?}"))?;
    let (finished, journal) = run_scripted(scenario, until)?;
    let mut sim = Simulation::new(initial);
    let mut checkpoints: Vec<Checkpoint> = Vec::new();
    for (index, attempt) in journal.attempts.iter().enumerate() {
        let tick = match attempt {
            Attempt::Accepted { record } => {
                sim = sim
                    .replay::<AirportModel>(record)
                    .map_err(|e| anyhow::anyhow!("experiment replay failed: {e:?}"))?;
                record.tick
            }
            Attempt::Held { tick, .. } => *tick,
        };
        let checkpoint = Checkpoint {
            tick,
            state: sim.state().clone(),
            attempts_end: index + 1,
        };
        // A tick is shown after all of its ordered decisions have been applied.
        if checkpoints.last().is_some_and(|c| c.tick == tick) {
            *checkpoints.last_mut().unwrap() = checkpoint;
        } else {
            checkpoints.push(checkpoint);
        }
    }
    anyhow::ensure!(
        journal.replay()? == finished && sim == finished,
        "experiment replay mismatch"
    );
    Ok(Experiment {
        complete: finished.state().complete(),
        end_tick: finished.tick(),
        checkpoints,
        journal,
    })
}

fn router_for(scenario: Scenario, until: u64) -> anyhow::Result<Router> {
    let data = Arc::new(experiment(scenario, until)?);
    let journal = data.clone();
    Ok(Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../templates/operations.html")) }),
        )
        .route(
            "/operations/data",
            get(move || {
                let data = data.clone();
                async move { Json((*data).clone()) }
            }),
        )
        .route(
            "/operations/journal",
            get(move || {
                let data = journal.clone();
                async move {
                    (
                        [(
                            "content-disposition",
                            "attachment; filename=airport-operations.json",
                        )],
                        Json(data.journal.clone()),
                    )
                }
            }),
        )
        .nest_service("/static", ServeDir::new("web")))
}

pub fn router() -> anyhow::Result<Router> {
    let scenario = if let Some(path) = std::env::var_os("SHADOW_OPERATIONS_SCENARIO") {
        anyhow::ensure!(
            std::fs::metadata(&path)?.len() <= 1_048_576,
            "operations scenario exceeds 1 MiB"
        );
        serde_json::from_slice(&std::fs::read(path)?)?
    } else {
        serde_json::from_str(include_str!("../config/two-flight-schedule.json"))?
    };
    let until = std::env::var("SHADOW_OPERATIONS_UNTIL")
        .unwrap_or_else(|_| "1000".into())
        .parse()?;
    router_for(scenario, until)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn scenario() -> Scenario {
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap()
    }
    #[test]
    fn checkpoints_preserve_waits_and_exact_final_state() {
        let data = experiment(scenario(), 1000).unwrap();
        assert!(data.complete);
        assert_eq!(data.end_tick, 44);
        let at = |tick| {
            &data
                .checkpoints
                .iter()
                .find(|c| c.tick == tick)
                .unwrap()
                .state
        };
        assert_eq!(at(14).stand_owner("A"), Ok(Some("FLIGHT_A")));
        assert_eq!(at(25).runway_owner(), Some("FLIGHT_B"));
        assert_eq!(at(27).runway_owner(), Some("FLIGHT_A"));
        assert_eq!(
            data.checkpoints.last().unwrap().state,
            *data.journal.replay().unwrap().state()
        );
        assert!(data
            .checkpoints
            .windows(2)
            .all(|w| w[0].tick < w[1].tick && w[0].attempts_end < w[1].attempts_end));
        assert!(!experiment(scenario(), 4).unwrap().complete);
        let mut blocked = scenario();
        blocked.flights[0].destination_stand = "A".into();
        assert!(!experiment(blocked, 1000).unwrap().complete);
        assert!(experiment(scenario(), 10_001).is_err());
    }
    #[tokio::test]
    async fn routes_are_read_only_and_export_the_verified_journal() {
        let app = router_for(scenario(), 1000).unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/operations/journal")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains("attachment"));
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let journal: Journal = serde_json::from_slice(&bytes).unwrap();
        assert!(journal.replay().unwrap().state().complete());
        for path in ["/", "/operations/data", "/operations/journal"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), 405);
        }
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/control/reset")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }
}
