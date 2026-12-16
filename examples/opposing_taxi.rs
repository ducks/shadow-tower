//! Compare an unresolved circular wait with configured passing-bay recovery.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use shadow_sim_core::{Record, Simulation};
use shadow_tower::surface_traffic::{Action, Config, Event, State, TrafficModel};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    config: Config,
    horizon: u64,
}
#[derive(Serialize, Deserialize)]
struct Run {
    policy: String,
    stop_reason: String,
    records: Vec<Record<Action, Event>>,
    frames: Vec<serde_json::Value>,
}
#[derive(Serialize, Deserialize)]
struct Artifact {
    version: u8,
    scenario: Scenario,
    runs: Vec<Run>,
}
fn verify(scenario: &Scenario, run: &Run) -> Result<Simulation<State>> {
    ensure!((1..=10000).contains(&scenario.horizon), "invalid horizon");
    let mut replay = Simulation::new(State::new(scenario.config.clone())?);
    ensure!(
        run.frames.len() == run.records.len() + 1,
        "frame count mismatch"
    );
    ensure!(
        serde_json::to_value(replay.state().snapshot()?)? == run.frames[0],
        "initial frame mismatch"
    );
    for (record, frame) in run.records.iter().zip(&run.frames[1..]) {
        replay = replay
            .replay::<TrafficModel>(record)
            .map_err(|e| anyhow::anyhow!("replay: {e:?}"))?;
        ensure!(
            serde_json::to_value(replay.state().snapshot()?)? == *frame,
            "frame mismatch"
        );
    }
    ensure!(replay.tick() <= scenario.horizon, "run exceeds horizon");
    let report = replay.state().report()?;
    ensure!(
        match run.stop_reason.as_str() {
            "complete" => report.complete,
            "resource_deadlock" => !report.complete && !report.cycles.is_empty(),
            "horizon" => !report.complete && replay.tick() == scenario.horizon,
            _ => false,
        },
        "stop reason disagrees with replay"
    );
    Ok(replay)
}
fn run(scenario: &Scenario, resolve: bool) -> Result<Run> {
    let mut sim = Simulation::new(State::new(scenario.config.clone())?);
    let mut records = vec![];
    let mut frames = vec![serde_json::to_value(sim.state().snapshot()?)?];
    let stop_reason = loop {
        let report = sim.state().report()?;
        if report.complete {
            break "complete";
        }
        if sim.tick() >= scenario.horizon {
            break "horizon";
        }
        let action = if !report.cycles.is_empty() {
            let mut escape = None;
            if resolve {
                'find: for id in report.cycles.iter().flatten() {
                    let plane = scenario
                        .config
                        .aircraft
                        .iter()
                        .find(|p| &p.id == id)
                        .unwrap();
                    for route in plane.routes.keys() {
                        let action = Action::Reroute {
                            flight_id: id.clone(),
                            route_id: route.clone(),
                        };
                        if sim
                            .propose::<TrafficModel>(sim.tick(), action.clone())
                            .is_ok()
                        {
                            escape = Some(action);
                            break 'find;
                        }
                    }
                }
            }
            match escape {
                Some(action) => action,
                None => break "resource_deadlock",
            }
        } else {
            Action::Advance
        };
        let tick = sim.tick() + u64::from(matches!(action, Action::Advance));
        let (next, record) = sim
            .propose::<TrafficModel>(tick, action)
            .map_err(|e| anyhow::anyhow!("transition: {e:?}"))?;
        sim = next;
        records.push(record);
        frames.push(serde_json::to_value(sim.state().snapshot()?)?);
    };
    let result = Run {
        policy: if resolve {
            "configured_escape"
        } else {
            "continue_assigned_routes"
        }
        .into(),
        stop_reason: stop_reason.into(),
        records,
        frames,
    };
    ensure!(verify(scenario, &result)? == sim, "final state mismatch");
    Ok(result)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 2,
        "usage: opposing_taxi SCENARIO.json NEW_OUTPUT.json | --replay ARTIFACT.json"
    );
    if args[0] == "--replay" {
        let artifact: Artifact = serde_json::from_slice(&std::fs::read(&args[1])?)?;
        ensure!(artifact.version == 1, "unsupported artifact version");
        for run in &artifact.runs {
            let sim = verify(&artifact.scenario, run)?;
            println!(
                "{}: replay verified at tick {}; {:?}",
                run.policy,
                sim.tick(),
                sim.state().report()?
            );
        }
        return Ok(());
    }
    let scenario: Scenario = serde_json::from_slice(&std::fs::read(&args[0])?)?;
    ensure!((1..=10000).contains(&scenario.horizon), "invalid horizon");
    let runs = vec![run(&scenario, false)?, run(&scenario, true)?];
    for run in &runs {
        println!(
            "{}: {}; tick {}; replay verified",
            run.policy,
            run.stop_reason,
            run.records.last().map_or(0, |r| r.tick)
        );
    }
    let output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    serde_json::to_writer_pretty(
        output,
        &Artifact {
            version: 1,
            scenario,
            runs,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scenario() -> Scenario {
        serde_json::from_str(include_str!("../config/opposing-taxi.json")).unwrap()
    }
    #[test]
    fn artifact_round_trip_checks_frames_events_and_outcomes() {
        let scenario = scenario();
        let artifact = Artifact {
            version: 1,
            runs: vec![
                run(&scenario, false).unwrap(),
                run(&scenario, true).unwrap(),
            ],
            scenario,
        };
        let mut decoded: Artifact =
            serde_json::from_str(&serde_json::to_string(&artifact).unwrap()).unwrap();
        for result in &decoded.runs {
            verify(&decoded.scenario, result).unwrap();
        }
        decoded.runs[0].stop_reason = "complete".into();
        assert!(verify(&decoded.scenario, &decoded.runs[0]).is_err());
        decoded.runs[0].stop_reason = "resource_deadlock".into();
        decoded.runs[0].frames[1]["tick"] = 999.into();
        assert!(verify(&decoded.scenario, &decoded.runs[0]).is_err());
        decoded.runs[1].records[0].events.clear();
        assert!(verify(&decoded.scenario, &decoded.runs[1]).is_err());
    }
    #[test]
    fn no_escape_stays_incomplete_and_short_horizon_is_not_deadlock() {
        let mut scenario = scenario();
        scenario.config.aircraft[0].routes.remove("via_bay");
        assert_eq!(
            run(&scenario, true).unwrap().stop_reason,
            "resource_deadlock"
        );
        scenario.horizon = 3;
        let result = run(&scenario, true).unwrap();
        assert_eq!(result.stop_reason, "horizon");
        assert!(verify(&scenario, &result)
            .unwrap()
            .state()
            .report()
            .unwrap()
            .cycles
            .is_empty());
    }
}
