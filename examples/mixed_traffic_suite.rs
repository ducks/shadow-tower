//! Offline arrival timing/stand-contention checks through the controller interface.
//! Export the mapped scenario first; no provider or credentials are used.
use serde::{Deserialize, Serialize};
use serde_json::json;
use shadow_tower::{
    operations::{Attempt, EventKind, FlightKind, Permission, Phase, Scenario},
    operations_benchmark,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Suite {
    version: u8,
    until: u64,
    max_calls: usize,
    cases: Vec<Case>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RequiredRelease {
    resource: String,
    flight_id: String,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    release_ticks: BTreeMap<String, u64>,
    initially_parked: Vec<String>,
    expected_complete: bool,
    expected_arrival_phase: Phase,
    minimum_holding_seconds: u64,
    maximum_holding_seconds: Option<u64>,
    required_landing_blocker: Option<String>,
    required_release_before_landing: Option<RequiredRelease>,
}
fn write(path: &Path, value: &impl Serialize) -> anyhow::Result<()> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    serde_json::to_writer_pretty(file, value)?;
    Ok(())
}
fn vary(base: &Scenario, case: &Case) -> anyhow::Result<Scenario> {
    let mut scenario = base.clone();
    for (id, tick) in &case.release_ticks {
        let flight = scenario
            .flights
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown flight {id}"))?;
        flight.release_tick = *tick;
    }
    for id in &case.initially_parked {
        let flight = scenario
            .flights
            .iter_mut()
            .find(|f| &f.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown parked flight {id}"))?;
        anyhow::ensure!(
            flight.kind != FlightKind::Arrival,
            "cannot park an inbound flight"
        );
        flight.spawn_on_release = false;
    }
    Ok(scenario)
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut scenario = None;
    let mut output = None;
    let mut selected_case = None;
    let mut suite = PathBuf::from("config/benchmarks/mixed-traffic-suite.json");
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing value for {arg}"))?;
        match arg.as_str() {
            "--scenario" => scenario = Some(PathBuf::from(value)),
            "--suite" => suite = value.into(),
            "--case" => selected_case = Some(value),
            "--output" => output = Some(PathBuf::from(value)),
            _ => anyhow::bail!(
                "usage: mixed_traffic_suite --scenario FILE --output NEW_DIRECTORY [--suite FILE] [--case ID]"
            ),
        }
    }
    let base: Scenario = serde_json::from_slice(&std::fs::read(
        scenario.ok_or_else(|| anyhow::anyhow!("--scenario required"))?,
    )?)?;
    let suite: Suite = serde_json::from_slice(&std::fs::read(suite)?)?;
    anyhow::ensure!(
        suite.version == 1
            && suite.until <= 10000
            && (1..=100).contains(&suite.max_calls)
            && (1..=20).contains(&suite.cases.len()),
        "invalid suite bounds"
    );
    let mut ids = BTreeSet::new();
    for case in &suite.cases {
        anyhow::ensure!(
            !case.id.is_empty()
                && case
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                && ids.insert(&case.id),
            "invalid or duplicate case id"
        );
        vary(&base, case)?;
    }
    anyhow::ensure!(
        selected_case
            .as_ref()
            .is_none_or(|id| ids.iter().any(|known| *known == id)),
        "unknown selected case"
    );
    let arrivals: Vec<_> = base
        .flights
        .iter()
        .filter(|f| f.kind == FlightKind::Arrival)
        .collect();
    anyhow::ensure!(arrivals.len() == 1, "expected exactly one inbound flight");
    let arrival_id = arrivals[0].id.clone();
    let output = output.ok_or_else(|| anyhow::anyhow!("--output required"))?;
    std::fs::create_dir(&output)?;
    write(&output.join("base-scenario.json"), &base)?;
    let mut rows = Vec::new();
    for case in suite
        .cases
        .into_iter()
        .filter(|case| selected_case.as_ref().is_none_or(|id| id == &case.id))
    {
        let scenario = vary(&base, &case)?;
        write(
            &output.join(format!("{}.scenario.json", case.id)),
            &scenario,
        )?;
        let result=operations_benchmark::run(scenario,suite.until,suite.max_calls,|input|async move {
            let index=input["clearance_checks"].as_array()
                .ok_or_else(||anyhow::anyhow!("suite requires graph observations"))?.iter()
                .position(|c|c["allowed"]==true).ok_or_else(||anyhow::anyhow!("no allowed request"))?;
            Ok(json!({"order":[index],"reason":"offline first available request; not a model decision"}).to_string())
        }).await?;
        let final_state = result.agent_journal.replay()?;
        let mut hold_start = None;
        let mut land_clearance = None;
        let mut final_approach = None;
        let mut holds = 0;
        let mut required_release_tick = None;
        for attempt in &result.agent_journal.attempts {
            if let Attempt::Accepted { record } = attempt {
                for e in &record.events {
                    if let (Some(required), EventKind::ResourceReleased { resource }) =
                        (&case.required_release_before_landing, &e.kind)
                    {
                        if e.flight_id == required.flight_id && resource == &required.resource {
                            required_release_tick.get_or_insert(e.tick);
                        }
                    }
                    if e.flight_id != arrival_id {
                        continue;
                    }
                    match e.kind {
                        EventKind::PhaseChanged {
                            to: Phase::Holding, ..
                        } => {
                            hold_start.get_or_insert(e.tick);
                        }
                        EventKind::PhaseChanged {
                            to: Phase::Landing, ..
                        } => {
                            final_approach = Some(e.tick);
                        }
                        EventKind::ClearanceAccepted {
                            permission: Permission::Land,
                            ..
                        } => land_clearance = Some(e.tick),
                        EventKind::ClearanceAccepted {
                            permission: Permission::Hold,
                            ..
                        } => holds += 1,
                        _ => {}
                    }
                }
            }
        }
        let holding_seconds = hold_start
            .map(|start| {
                final_approach
                    .unwrap_or(final_state.tick())
                    .saturating_sub(start)
            })
            .unwrap_or(0);
        let final_phase = final_state.state().flights()[&arrival_id].phase();
        let landing_blockers: BTreeSet<String> = result
            .exchanges
            .iter()
            .flat_map(|e| {
                e.observation["clearance_checks"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .filter(|c| c["flight_id"] == arrival_id && c["permission"] == "land")
            .flat_map(|c| c["blockers"].as_array().into_iter().flatten())
            .flat_map(|b| b["other_resources"].as_array().into_iter().flatten())
            .filter_map(|r| r.as_str().map(str::to_owned))
            .collect();
        let passed = result.agent.complete == case.expected_complete
            && final_phase == case.expected_arrival_phase
            && holding_seconds >= case.minimum_holding_seconds
            && case
                .maximum_holding_seconds
                .is_none_or(|max| holding_seconds <= max)
            && case
                .required_landing_blocker
                .as_ref()
                .is_none_or(|r| landing_blockers.contains(r))
            && (case.required_release_before_landing.is_none()
                || required_release_tick
                    .zip(land_clearance)
                    .is_some_and(|(released, land)| released <= land))
            && result.agent.held_requests == 0
            && matches!(result.stop_reason.as_str(), "complete" | "horizon");
        let row = json!({"case":case,"passed":passed,"controller":"offline_first_available",
            "agent":result.agent,"resource_aware_baseline":result.resource_aware_baseline,
            "stop_reason":result.stop_reason,"calls":result.exchanges.len(),
            "arrival_phase":final_phase,"holding_seconds":holding_seconds,
            "landing_blockers_observed":landing_blockers,
            "required_release_tick":required_release_tick,
            "hold_instructions":holds,"land_clearance_tick":land_clearance,"final_approach_tick":final_approach,
            "maximum_observation_bytes":result.exchanges.iter().map(|e|e.observation.to_string().len()).max(),
            "all_journals_replay_verified":true});
        write(&output.join(format!("{}.json", case.id)), &result)?;
        println!("{}", row);
        rows.push(row);
    }
    write(&output.join("summary.json"), &rows)?;
    anyhow::ensure!(
        rows.iter().all(|r| r["passed"] == true),
        "suite failed; inspect saved evidence"
    );
    Ok(())
}
