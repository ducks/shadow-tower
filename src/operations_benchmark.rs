//! Bounded controller experiments over the same transition model as the baseline.
use crate::operations::{
    run_resource_aware, run_scripted, Action, AirportModel, Attempt, EventKind, Journal, Phase,
    Rejection, Scenario, State,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shadow_sim_core::Simulation;
use std::future::Future;

pub const INSTRUCTION: &str = "You control a synthetic airport scheduling experiment. Return only JSON: {\"order\":[0,1],\"reason\":\"brief explanation\"}. order is an ordered subset of indices into pending_requests; each index may appear once. Omitted requests wait. An empty order waits for the next movement/release, or one tick if none exists. Requests execute sequentially at the current tick; resource conflicts are rejected by the engine. You cannot advance time or move aircraft yourself. Minimize completion time and waiting while completing ALL flights. Pushback needs the shared surface, retained through taxi-out. Takeoff needs the runway. Landing atomically reserves destination stand and runway. Taxi-in needs surface; runway remains held until exit completes. Parked aircraft retain their stands. Use the provided state, future releases and stage durations to reason about contention. No geography or physical separation beyond these resources is modeled.";

pub const GRAPH_INSTRUCTION: &str = "You control a simulated airport with an operational route graph and tracked ground sections. Return only JSON: {\"order\":[0,1],\"reason\":\"brief explanation\"}. order is an ordered subset of pending_requests indices, with no duplicates. Omitted requests wait. All requests in your order execute at the SAME simulation tick, with no movement or elapsed time between them. A clearance starts a movement; it does not complete it or immediately free the stand, taxiway, or runway occupied by that aircraft. Do not include a currently blocked request on the assumption that an earlier clearance in the batch will move its blocker out of the way. Wait for a later observation to confirm the resource has cleared. The engine revalidates each request sequentially, so individually allowed requests can still conflict when combined. Choose sensible sequencing and minimize completion time and waiting while completing ALL flights. Consider adjacent stand movements, shared paths, common holding points and downstream contention; allowed is not a recommendation. Graph relationships describe potential contention, while clearance_checks identify current blockers. Each check references movement_id and downstream_movement_id in airport_graph.movements; their relationships are in airport_graph.relationships. Each relationship is UNDIRECTED and stored only under its lexicographically smaller movement ID, with other_movement identifying the second endpoint. Inspect both endpoints when looking for conflicts; an empty list under one movement does not mean it has no relationships. Do not treat every shared route as a prohibition on simultaneous movement. You cannot move aircraft or alter resources. Ground reservations cover each pushback; taxi-in and taxi-out normally reserve their entire routes. When taxi_following is configured, both use rolling braking envelopes and automatic spacing instead; they can queue and resume within the existing clearance. Arrival runway exits remain reserved upfront. Runway and destination stand constraints remain enforced. Ground sections release behind the aircraft with its configured extent. Flights with spawn_on_release start scheduled and have no physical occupancy until the engine can acquire their origin stand and initial footprint at or after release_tick. Spawning is automatic; scheduled flights cannot receive clearances. Departure footprints persist until takeoff completes; arrival entry footprints are held from landing clearance. These are conservative simulation rules, not real airport operating procedures or a rigid-body collision model. Decisions are requested when an available clearance or a flight phase changes. If no request is currently allowed, the engine waits for movement/release without calling you; a resource deadlock stops the run. Omitting an available request while traffic moves waits until the next phase or clearance-availability change, not an arbitrary timed delay. If nothing is moving or scheduled, an empty order waits one tick and can exhaust the call limit. Use action_definitions for the purpose, use conditions and engine effect of each pending permission. These definitions do not override clearance_checks. Phraseology templates are reference guidance, not commands to render; return request indices only. Ground follow, hold_position, arbitrary hold_short, continue_taxi and cross_runway are not implemented and must not be invented. Use airport_graph, traffic, ground_progress and clearance_checks; their coordinates describe clearance endpoints, not live aircraft coordinates. Return flights use the illustrative circuit. Arrival flights spawn airborne, fly inbound, and automatically keep circling in Holding until cleared to Land. Hold explicitly continues the existing loop without resetting it. Choose at most one request per flight in a response. Landing clearance reserves the runway and destination stand immediately, plus the complete exit/taxi-in path by default. With taxi_following configured, only the runway exit corridor and buffer are reserved upfront; taxi-in uses rolling braking reservations and may queue and resume automatically. Runway release follows actual exit progress, and parking requires stopping at the stand. For arrivals, if issued mid-loop, the aircraft finishes that loop before beginning final approach. A configured synthetic arrival is not the published reference approach, and airborne separation is not enforced. Departure flights with a configured departure_profile follow that route until handoff, then finish as departed without landing or parking. Their runway releases before airborne handoff. Published approaches remain reference only. Published restrictions are not selected flight levels or new clearances; explicit simulation profiles supply altitude and speed. Unsupported legs and missed approaches must not be inferred as direct connections.";

pub fn instruction_for(scenario: &Scenario) -> &'static str {
    if scenario.surface.is_some() {
        GRAPH_INSTRUCTION
    } else {
        INSTRUCTION
    }
}

fn pending(state: &State, tick: u64) -> Vec<Action> {
    state
        .flights()
        .iter()
        .flat_map(|(id, f)| {
            f.pending_permissions(tick)
                .into_iter()
                .map(|permission| Action::Clear {
                    flight_id: id.clone(),
                    permission,
                })
        })
        .collect()
}
fn checks(
    state: &State,
    tick: u64,
    requests: &[Action],
) -> Vec<crate::operations_graph::Assessment> {
    requests
        .iter()
        .map(|action| match action {
            Action::Clear {
                flight_id,
                permission,
            } => state.assess_clearance(tick, flight_id, *permission),
            Action::Advance => unreachable!(),
        })
        .collect()
}
fn signature(
    state: &State,
    requests: &[Action],
    checks: &[crate::operations_graph::Assessment],
) -> Value {
    json!({"requests":requests,"allowed":checks.iter().map(|c|c.allowed).collect::<Vec<_>>(),"phases":state.flights().iter().map(|(id,f)|(id,f.phase(), if f.phase() == Phase::Holding {f.phase_started_tick()} else {0})).collect::<Vec<_>>()})
}
fn graph_observation(
    state: &State,
    scenario: &Scenario,
    tick: u64,
    until: u64,
    requests: &[Action],
    checks: &[crate::operations_graph::Assessment],
) -> Value {
    let plan = scenario.surface.as_ref().expect("segmented observation");
    // Counts and movement links preserve every relationship. Example cell IDs
    // are diagnostics available from the full graph, not controller decisions.
    let mut graph =
        serde_json::to_value(state.airport_graph().summary()).expect("serializable graph");
    for (movement, relations) in graph["relationships"].as_object_mut().unwrap() {
        // Symmetric relationships need only one copy in a bounded model observation.
        relations
            .as_array_mut()
            .unwrap()
            .retain(|r| r["other_movement"].as_str().unwrap() > movement.as_str());
        for relation in relations.as_array_mut().unwrap() {
            relation.as_object_mut().unwrap().remove("examples");
        }
    }
    let compact_checks: Vec<_> = checks
        .iter()
        .map(|check| {
            json!({
                    "tick":check.tick,"flight_id":check.flight_id,"permission":check.permission,
                    "allowed":check.allowed,"rejection":check.rejection,
            "blockers":check.blockers.iter().map(|b|json!({"owner":b.owner,
                "occupied_section_count":b.occupied_section_count,
                "reserved_section_count":b.reserved_section_count,
                "other_resources":b.other_resources})).collect::<Vec<_>>(),
                    "movement_id":check.movement.as_ref().map(|m| &m.id),
                    "downstream_movement_id":check.downstream.as_ref().map(|m| &m.id),
                    "explanation":check.explanation
                })
        })
        .collect();
    json!({"schema":"airport_graph_v4","tick":tick,"horizon":until,"decision_policy":"phase_or_clearance_availability_change",
        "airport_graph":graph,"published_routes":scenario.procedures.as_ref().map(|p|p.observation()),"traffic":state.flights(),"ground_progress":state.surface_traffic(),"taxi_following":scenario.surface.as_ref().and_then(|s|s.following.as_ref()),
        "position_reference":"fuselage midpoint distance along assigned ground route; runway handoff claims are conservative",
        "aircraft_dimensions":plan.dimensions,"clearance_margin_m":plan.margin_m,
        "runway_owner":state.runway_owner(),"stand_owners":scenario.stands.iter().map(|stand|(stand,state.stand_owner(stand).unwrap())).collect::<std::collections::BTreeMap<_,_>>(),
        "pending_requests":requests,"clearance_checks":compact_checks})
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    order: Vec<usize>,
    reason: String,
}
#[derive(Debug, Serialize)]
pub struct Metrics {
    pub complete: bool,
    pub final_tick: u64,
    pub parked_flights: usize,
    pub departed_flights: usize,
    pub accepted_clearances: usize,
    pub held_requests: usize,
    /// Only resolved waits; incomplete runs must not be ranked by this alone.
    pub resolved_wait_ticks: u64,
}
pub fn metrics(sim: &Simulation<State>, journal: &Journal) -> Metrics {
    let mut result = Metrics {
        complete: sim.state().complete(),
        final_tick: sim.tick(),
        departed_flights: sim
            .state()
            .flights()
            .values()
            .filter(|f| f.phase() == Phase::Departed)
            .count(),
        parked_flights: sim
            .state()
            .flights()
            .values()
            .filter(|f| f.phase() == Phase::Parked)
            .count(),
        accepted_clearances: 0,
        held_requests: 0,
        resolved_wait_ticks: 0,
    };
    for attempt in &journal.attempts {
        match attempt {
            Attempt::Held { .. } => result.held_requests += 1,
            Attempt::Accepted { record } => {
                for event in &record.events {
                    if let EventKind::ClearanceAccepted { wait_ticks, .. } = event.kind {
                        result.accepted_clearances += 1;
                        result.resolved_wait_ticks += wait_ticks;
                    }
                }
            }
        }
    }
    result
}
#[derive(Clone, Debug, Serialize)]
pub struct Exchange {
    pub observation: Value,
    pub reply: Option<String>,
    pub error: Option<String>,
}
#[derive(Debug, Serialize)]
pub struct Benchmark {
    pub version: u8,
    pub instruction: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_catalog: Option<crate::controller_actions::Catalog>,
    pub decision_policy: &'static str,
    pub until: u64,
    pub max_calls: usize,
    pub stop_reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taxi_deadlock: Option<crate::operations_surface::TaxiDeadlock>,
    pub baseline: Metrics,
    pub baseline_journal: Journal,
    pub resource_aware_baseline: Metrics,
    pub resource_aware_journal: Journal,
    pub agent: Metrics,
    pub agent_journal: Journal,
    pub exchanges: Vec<Exchange>,
}

/// Invalid/provider replies stop the experiment with evidence, never fall back
/// to the scripted controller. A callback makes offline transport tests possible.
pub async fn run<F, Fut>(
    scenario: Scenario,
    until: u64,
    max_calls: usize,
    decide: F,
) -> anyhow::Result<Benchmark>
where
    F: FnMut(Value) -> Fut,
    Fut: Future<Output = anyhow::Result<String>>,
{
    run_observed(scenario, until, max_calls, decide, |_, _, _| async {
        Ok(())
    })
    .await
}

/// The observer must persist before publishing. Its failure stops further actions
/// and model calls. Observations are owned snapshots, never mutable engine state.
pub async fn run_observed<F, Fut, O, Observed>(
    scenario: Scenario,
    until: u64,
    max_calls: usize,
    mut decide: F,
    mut observe: O,
) -> anyhow::Result<Benchmark>
where
    F: FnMut(Value) -> Fut,
    Fut: Future<Output = anyhow::Result<String>>,
    O: FnMut(Journal, Vec<Exchange>, &'static str) -> Observed,
    Observed: Future<Output = anyhow::Result<()>>,
{
    let segmented = scenario.surface.is_some();
    let instruction = instruction_for(&scenario);
    let action_catalog = if segmented {
        Some(crate::controller_actions::Catalog::from_env()?)
    } else {
        None
    };
    anyhow::ensure!(
        until <= 10_000 && (1..=100).contains(&max_calls) && scenario.flights.len() <= 32,
        "benchmark limits: horizon <= 10000, calls 1..=100, flights <= 32"
    );
    let (baseline_sim, baseline_journal) = run_scripted(scenario.clone(), until)?;
    let (aware_sim, resource_aware_journal) = run_resource_aware(scenario.clone(), until)?;
    let mut sim = Simulation::new(
        State::from_scenario(&scenario).map_err(|e| anyhow::anyhow!("invalid scenario: {e:?}"))?,
    );
    let mut journal = Journal {
        version: 1,
        scenario,
        attempts: vec![],
    };
    let mut exchanges = vec![];
    let mut tick = 0;
    let mut last_signature: Option<Value> = None;
    let stop_reason = loop {
        let (next, record) = sim
            .propose::<AirportModel>(tick, Action::Advance)
            .map_err(|e| anyhow::anyhow!("advance: {e:?}"))?;
        journal.attempts.push(Attempt::Accepted { record });
        sim = next;
        observe(journal.clone(), exchanges.clone(), "advancing").await?;
        if sim.state().complete() {
            break "complete";
        }
        if sim.state().taxi_deadlock().is_some() {
            break "resource_deadlock";
        }
        let requests = pending(sim.state(), tick);
        let assessments = if segmented {
            checks(sim.state(), tick, &requests)
        } else {
            vec![]
        };
        let current_signature = segmented.then(|| signature(sim.state(), &requests, &assessments));
        let future = sim.state().next_activity_tick(tick);
        let available = assessments.iter().any(|a| a.allowed);
        if segmented && !requests.is_empty() && !available && future.is_none() {
            break "resource_deadlock";
        }
        let call_model = !requests.is_empty()
            && (!segmented
                || (available && (current_signature != last_signature || future.is_none())));
        if call_model {
            if exchanges.len() == max_calls {
                break "call_limit";
            }
            let mut observation = if segmented {
                graph_observation(
                    sim.state(),
                    &journal.scenario,
                    tick,
                    until,
                    &requests,
                    &assessments,
                )
            } else {
                json!({"tick":tick,"horizon":until,"state":sim.state(),"pending_requests":requests,
                    "previous_attempts":journal.attempts.iter().rev().take(12).collect::<Vec<_>>()})
            };
            if let Some(catalog) = &action_catalog {
                observation["action_catalog_version"] = json!(catalog.version);
                observation["action_definitions"] =
                    serde_json::to_value(catalog.for_requests(&requests))?;
            }
            if segmented && serde_json::to_vec(&observation)?.len() > 65_536 {
                break "observation_limit";
            }
            observe(journal.clone(), exchanges.clone(), "awaiting_model").await?;
            let response = decide(observation.clone()).await;
            let mut exchange = Exchange {
                observation,
                reply: None,
                error: None,
            };
            let reply = match response {
                Ok(reply) => reply,
                Err(_) => {
                    exchange.error = Some("provider request failed; no fallback applied".into());
                    exchanges.push(exchange);
                    break "provider_error";
                }
            };
            exchange.reply = Some(reply.clone());
            let decision = serde_json::from_str::<Decision>(&reply);
            let valid = decision.as_ref().is_ok_and(|d| {
                d.reason.len() <= 2000
                    && d.order.len() <= requests.len()
                    && d.order.iter().all(|i| *i < requests.len())
                    && d.order
                        .iter()
                        .filter_map(|i| requests.get(*i))
                        .filter_map(|a| match a {
                            Action::Clear { flight_id, .. } => Some(flight_id),
                            _ => None,
                        })
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        == d.order.len()
                    && d.order
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        == d.order.len()
            });
            if !valid {
                exchange.error = Some(
                    "expected unique in-range request indices and a reason <= 2000 bytes".into(),
                );
                exchanges.push(exchange);
                break "invalid_reply";
            }
            exchanges.push(exchange);
            for index in decision.unwrap().order {
                let action = requests[index].clone();
                match sim.propose::<AirportModel>(tick, action.clone()) {
                    Ok((next, record)) => {
                        journal.attempts.push(Attempt::Accepted { record });
                        sim = next;
                    }
                    Err(shadow_sim_core::Error::Domain(
                        reason @ Rejection::ResourceBusy { .. },
                    )) => {
                        journal.attempts.push(Attempt::Held {
                            tick,
                            action,
                            reason,
                        });
                    }
                    Err(e) => anyhow::bail!("unexpected clearance failure: {e:?}"),
                }
            }
        }
        if segmented && call_model {
            let remaining = pending(sim.state(), tick);
            last_signature = Some(signature(
                sim.state(),
                &remaining,
                &checks(sim.state(), tick, &remaining),
            ));
        }
        observe(journal.clone(), exchanges.clone(), "decisions_applied").await?;
        if sim.state().complete() {
            break "complete";
        }
        if tick == until {
            break "horizon";
        }
        tick = sim
            .state()
            .next_activity_tick(tick)
            .unwrap_or(tick + 1)
            .min(until);
    };
    anyhow::ensure!(
        journal.replay()? == sim
            && baseline_journal.replay()? == baseline_sim
            && resource_aware_journal.replay()? == aware_sim,
        "replay mismatch"
    );
    Ok(Benchmark {
        version: if segmented { 3 } else { 2 },
        instruction,
        action_catalog,
        decision_policy: if segmented {
            "phase_or_clearance_availability_change"
        } else {
            "every_pending_activity"
        },
        until,
        max_calls,
        stop_reason: stop_reason.into(),
        taxi_deadlock: sim.state().taxi_deadlock(),
        baseline: metrics(&baseline_sim, &baseline_journal),
        baseline_journal,
        resource_aware_baseline: metrics(&aware_sim, &resource_aware_journal),
        resource_aware_journal,
        agent: metrics(&sim, &journal),
        agent_journal: journal,
        exchanges,
    })
}
