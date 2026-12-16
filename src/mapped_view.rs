//! Existing airport map backed by verified multi-flight geographic playback.
use crate::mapped_operations::Geometry;
use askama::Template;
use axum::{extract::Query, response::Html, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use shadow_sim_core::Simulation;
use shadow_tower::operations::{
    run_resource_aware, AirportModel, Attempt, EventKind, Journal, State,
};
use std::{collections::BTreeMap, path::Path, sync::Arc};
use tower_http::services::ServeDir;
#[derive(Template)]
#[template(path = "index.html")]
struct Page {
    view_only: bool,
    airport: crate::domain::Airport,
}
#[derive(Deserialize, Default)]
struct Seek {
    #[serde(default)]
    tick: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GraphQuery {
    #[serde(default)]
    full: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearanceQuery {
    flight_id: String,
    #[serde(default)]
    before_clearances: bool,
    permission: shadow_tower::operations::Permission,
    tick: Option<u64>,
}
pub fn geometry() -> anyhow::Result<Geometry> {
    Geometry::load(Path::new(
        &std::env::var("SHADOW_MAP_CONFIG")
            .unwrap_or_else(|_| "config/kpdx-multi-flight.json".into()),
    ))
}
pub(crate) fn frames(
    geometry: &Geometry,
    journal: &Journal,
    label: &str,
) -> anyhow::Result<Vec<Value>> {
    anyhow::ensure!(
        journal.scenario == geometry.scenario,
        "journal does not match mapped routes and derived timings"
    );
    let finished = journal.replay()?;
    anyhow::ensure!(
        finished.tick() <= geometry.config.horizon,
        "journal exceeds map horizon"
    );
    let mut cursor = FrameCursor::new(geometry)?;
    cursor.start_tick = journal.attempts.iter().find_map(|attempt| match attempt {
        Attempt::Accepted { record }
            if matches!(
                record.action,
                shadow_tower::operations::Action::Clear { .. }
            ) =>
        {
            Some(record.tick)
        }
        _ => None,
    });
    (0..=finished.tick())
        .map(|tick| {
            cursor.apply_through(journal, tick)?;
            cursor.frame(
                geometry,
                tick,
                label,
                finished.tick(),
                finished.state().complete(),
            )
        })
        .collect()
}

/// Incremental accepted-action replay for both playback and live publication.
/// Rendering never advances the authoritative replay cursor.
pub(crate) struct FrameCursor {
    sim: Simulation<State>,
    cursor: usize,
    messages: Vec<Value>,
    holds: BTreeMap<String, String>,
    start_tick: Option<u64>,
    departure_routes: Vec<Value>,
    arrival_routes: Vec<Value>,
}
impl FrameCursor {
    pub(crate) fn new(geometry: &Geometry) -> anyhow::Result<Self> {
        Ok(Self {
            sim: Simulation::new(
                State::from_scenario(&geometry.scenario).map_err(|e| anyhow::anyhow!("{e:?}"))?,
            ),
            cursor: 0,
            messages: vec![],
            holds: BTreeMap::new(),
            start_tick: None,
            departure_routes: geometry.departure_overlays(),
            arrival_routes: geometry.arrival_overlays(),
        })
    }
    pub(crate) fn apply_through(&mut self, journal: &Journal, tick: u64) -> anyhow::Result<()> {
        while let Some(attempt) = journal.attempts.get(self.cursor) {
            let at = match attempt {
                Attempt::Accepted { record } => record.tick,
                Attempt::Held { tick, .. } => *tick,
            };
            if at > tick {
                break;
            }
            match attempt {
                Attempt::Accepted { record } => {
                    self.sim = self
                        .sim
                        .replay::<AirportModel>(record)
                        .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                    for event in &record.events {
                        if let EventKind::ClearanceAccepted {
                            permission,
                            wait_ticks,
                        } = event.kind
                        {
                            self.start_tick.get_or_insert(record.tick);
                            self.holds.remove(&event.flight_id);
                            self.messages.push(json!({"id":format!("{}-{}",event.flight_id,self.cursor),"speaker":"controller","callsign":event.flight_id,"text":format!("T{}: {permission:?} accepted; waited {wait_ticks}s.", event.tick),"audio_url":null}));
                        }
                    }
                }
                Attempt::Held { action, reason, .. } => {
                    if let shadow_tower::operations::Action::Clear { flight_id, .. } = action {
                        self.holds.insert(flight_id.clone(), format!("{reason:?}"));
                    }
                }
            }
            self.cursor += 1;
        }
        Ok(())
    }
    pub(crate) fn frame(
        &self,
        geometry: &Geometry,
        tick: u64,
        label: &str,
        end_tick: u64,
        complete: bool,
    ) -> anyhow::Result<Value> {
        let departure_routes = &self.departure_routes;
        let arrival_routes = &self.arrival_routes;
        let aircraft: Vec<_> = self
            .sim
            .state()
            .flights()
            .iter()
            .filter(|(_, f)| {
                !matches!(
                    f.phase(),
                    shadow_tower::operations::Phase::Departed
                        | shadow_tower::operations::Phase::Scheduled
                )
            })
            .map(|(id, f)| geometry.aircraft(id, f, tick))
            .collect();
        let blocked: Vec<String> = self
            .sim
            .state()
            .flights()
            .iter()
            .filter_map(|(id, flight)| {
                let permission = flight.pending_permission(tick)?;
                let assessment = self.sim.state().assess_clearance(tick, id, permission);
                match assessment.rejection {
                    Some(shadow_tower::operations::Rejection::ResourceBusy { .. }) => {
                        Some(assessment.explanation)
                    }
                    _ => None,
                }
            })
            .collect();
        let phases = aircraft
            .iter()
            .map(|a| format!("{}: {}", a.observation.callsign, a.inferred_phase))
            .collect::<Vec<_>>()
            .join(" · ");
        let surface_cells: Vec<Value> = geometry
            .config
            .surface
            .as_ref()
            .map(|config| {
                self.sim
                    .state()
                    .surface_claims()
                    .into_iter()
                    .filter_map(|(id, claim)| {
                        let owner = claim.occupied_by?;
                        Some(json!({"id":id,"owner":owner,"bounds":config.bounds(&id)?}))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut resource_state = serde_json::to_value(self.sim.state())?;
        if geometry.config.surface.is_some() {
            // The journal retains full section evidence; avoid duplicating long
            // forward reservations into every map frame.
            resource_state.as_object_mut().unwrap().remove("surface");
        }
        let traffic: Vec<_> = self
            .sim
            .state()
            .flights()
            .iter()
            .map(|(id, f)| geometry.traffic(id, f, tick, self.sim.state().airport_graph()))
            .collect();
        Ok(
            json!({"arrival_routes":arrival_routes,"departure_routes":departure_routes,"traffic":traffic,"surface_cells":surface_cells,"segmented_surface":geometry.config.surface.is_some(),"tick":tick,"mode":"operations_map","generation":0,"playing":tick<end_tick,
            "aircraft":aircraft,"transmissions":self.messages.iter().rev().take(12).collect::<Vec<_>>(),"cockpit_transmissions":[],
            "runway_occupancy":self.sim.state().runway_owner().unwrap_or("Available"),
            "status":format!("{label} · {phases}{}", if blocked.is_empty() {String::new()} else {format!(" · {}",blocked.join(" · "))}),"map_playback":{"flight_count":geometry.scenario.flights.len(),"start_tick":self.start_tick.unwrap_or(0),"end_tick":end_tick,"step":geometry.config.seconds_per_frame,"frame_ms":geometry.config.frame_ms,"label":label,"complete":complete},
            "taxi_deadlock":self.sim.state().taxi_deadlock(),"resource_state":resource_state,"held_requests":self.holds,"blocked_clearances":blocked}),
        )
    }
}
pub fn router() -> anyhow::Result<Router> {
    let geometry = geometry()?;
    let (journal, label) = if let Some(path) = std::env::var_os("SHADOW_MAP_JOURNAL") {
        let value: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        if let Some(benchmark) = value.get("benchmark") {
            (
                serde_json::from_value(benchmark["agent_journal"].clone())?,
                "Recorded agent schedule",
            )
        } else {
            (serde_json::from_value(value)?, "Recorded schedule")
        }
    } else {
        (
            run_resource_aware(geometry.scenario.clone(), geometry.config.horizon)?.1,
            "Scripted resource-aware schedule",
        )
    };
    let frames = Arc::new(frames(&geometry, &journal, label)?);
    let start_tick = frames[0]["map_playback"]["start_tick"].as_u64().unwrap() as usize;
    let airport = geometry.package.airport.clone();
    let page = Page {
        view_only: true,
        airport: airport.clone(),
    }
    .render()?;
    let scenario = geometry.scenario.clone();
    let graph_state = State::from_scenario(&scenario).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let graph_summary = serde_json::to_value(graph_state.airport_graph().summary())?;
    let full_graph = serde_json::to_value(graph_state.airport_graph())?;
    let route_context = scenario.procedures.as_ref().map(|p| p.observation());
    let traffic_frames = frames.clone();
    let query_journal = Arc::new(journal.clone());
    Ok(Router::new()
        .route(
            "/",
            get(move || {
                let page = page.clone();
                async move { Html(page) }
            }),
        )
        .route(
            "/state",
            get(move |Query(seek): Query<Seek>| {
                let airport = airport.clone();
                let frames = frames.clone();
                async move {
                    Json(
                        json!({"airport":airport,"snapshot":frames[seek.tick.unwrap_or(start_tick).min(frames.len()-1)]}),
                    )
                }
            }),
        )
        .route("/operations/traffic", get(move |Query(seek): Query<Seek>| {
            let frames = traffic_frames.clone();
            async move {
                let tick = seek.tick.unwrap_or(start_tick);
                let frame = frames.get(tick).ok_or((axum::http::StatusCode::BAD_REQUEST, "tick outside recorded trajectory"))?;
                Ok::<_, (axum::http::StatusCode, &str)>(Json(json!({"tick":tick,"query_point":"after_recorded_actions","traffic":frame["traffic"]})))
            }
        }))
        .route("/operations/routes", get(move || {
            let context = route_context.clone();
            async move { Json(context) }
        }))
        .route("/operations/graph",get(move |Query(query):Query<GraphQuery>| {
            let graph=if query.full { full_graph.clone() } else {graph_summary.clone()};
            async move {Json(graph)}
        }))
        .route("/operations/clearance",get(move |Query(query):Query<ClearanceQuery>| {
            let journal=query_journal.clone();
            async move {
                let tick=query.tick.unwrap_or(start_tick as u64);
                tokio::task::spawn_blocking(move || {
                    let sim=if query.before_clearances { journal.replay_before_clearances(tick) } else {journal.replay_at(tick)}.map_err(|e|(axum::http::StatusCode::BAD_REQUEST,e.to_string()))?;
                    let mut value=serde_json::to_value(sim.state().assess_clearance(tick,&query.flight_id,query.permission)).expect("serializable assessment");
                    value["query_point"]=json!(if query.before_clearances {"before_clearances"} else {"after_recorded_actions"});
                    Ok::<_,(axum::http::StatusCode,String)>(Json(value))
                }).await.map_err(|_|(axum::http::StatusCode::INTERNAL_SERVER_ERROR,"clearance query failed".into()))?
            }
        }))
        .route(
            "/operations/scenario",
            get(move || {
                let s = scenario.clone();
                async move { Json(s) }
            }),
        )
        .route(
            "/operations/journal",
            get(move || {
                let j = journal.clone();
                async move { Json(j) }
            }),
        )
        .nest_service("/static", ServeDir::new("web")))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapped_routes_complete_without_teleports_and_release_after_exit() {
        let g = geometry().unwrap();
        let (sim, journal) = run_resource_aware(g.scenario.clone(), g.config.horizon).unwrap();
        assert!(sim.state().complete());
        let frames = frames(&g, &journal, "test").unwrap();
        for pair in frames.windows(2) {
            for (a, b) in pair[0]["aircraft"]
                .as_array()
                .unwrap()
                .iter()
                .zip(pair[1]["aircraft"].as_array().unwrap())
            {
                let a = &a["observation"];
                let b = &b["observation"];
                let dlat =
                    (a["latitude"].as_f64().unwrap() - b["latitude"].as_f64().unwrap()) * 111195.;
                let dlon = (a["longitude"].as_f64().unwrap() - b["longitude"].as_f64().unwrap())
                    * 111195.
                    * 0.7;
                assert!(dlat.hypot(dlon) < 400., "position discontinuity");
            }
        }
        for frame in &frames {
            for a in frame["aircraft"].as_array().unwrap() {
                if a["inferred_phase"] == "exiting runway" {
                    assert_eq!(frame["runway_occupancy"], a["observation"]["callsign"]);
                }
            }
        }
        assert!(frames.iter().any(|f| f["blocked_clearances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason.as_str().unwrap().contains("runway/10L"))));
        for frame in &frames {
            for a in frame["aircraft"].as_array().unwrap() {
                if a["inferred_phase"] == "taxiing in" || a["inferred_phase"] == "parked" {
                    assert_ne!(frame["runway_occupancy"], a["observation"]["callsign"]);
                }
            }
        }
        assert_ne!(
            frames[0]["aircraft"][0]["observation"]["latitude"],
            frames[0]["aircraft"][1]["observation"]["latitude"]
        );
        assert!(frames.iter().any(|f| f["aircraft"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["inferred_phase"] == "holding short")));
        let mut wrong = journal;
        wrong.scenario.flights[0].durations.runway_exit += 1;
        assert!(super::frames(&g, &wrong, "bad").is_err());
    }
}
