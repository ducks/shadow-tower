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
    pub accepted_clearances: usize,
    pub held_requests: usize,
    /// Only resolved waits; incomplete runs must not be ranked by this alone.
    pub resolved_wait_ticks: u64,
}
pub fn metrics(sim: &Simulation<State>, journal: &Journal) -> Metrics {
    let mut result = Metrics {
        complete: sim.state().complete(),
        final_tick: sim.tick(),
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
    pub until: u64,
    pub max_calls: usize,
    pub stop_reason: String,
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
    anyhow::ensure!(
        scenario.surface.is_none(),
        "segmented scenarios require scripted validation before model benchmarking"
    );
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
        let requests: Vec<_> = sim
            .state()
            .flights()
            .iter()
            .filter_map(|(id, f)| {
                f.pending_permission(tick).map(|permission| Action::Clear {
                    flight_id: id.clone(),
                    permission,
                })
            })
            .collect();
        if !requests.is_empty() {
            if exchanges.len() == max_calls {
                break "call_limit";
            }
            let observation = json!({"tick":tick,"horizon":until,"state":sim.state(),"pending_requests":requests,
                "previous_attempts":journal.attempts.iter().rev().take(12).collect::<Vec<_>>()});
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
        version: 2,
        instruction: INSTRUCTION,
        until,
        max_calls,
        stop_reason: stop_reason.into(),
        baseline: metrics(&baseline_sim, &baseline_journal),
        baseline_journal,
        resource_aware_baseline: metrics(&aware_sim, &resource_aware_journal),
        resource_aware_journal,
        agent: metrics(&sim, &journal),
        agent_journal: journal,
        exchanges,
    })
}
