//! Headless taxi-following exercise; no provider calls or airport UI.
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use shadow_sim_core::{Record, Simulation};
use shadow_tower::taxi_following::{Action, Config, Event, State, Status, TaxiModel};
use std::io::Write;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    version: u8,
    config: Config,
    until: u64,
    commands: Vec<Command>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Command {
    tick: u64,
    action: Action,
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 2,
        "usage: taxi_following SCENARIO.json NEW_OUTPUT.json"
    );
    let scenario: Scenario = serde_json::from_slice(&std::fs::read(&args[0])?)?;
    ensure!(
        scenario.version == 1 && scenario.until <= 10000 && scenario.commands.len() <= 100,
        "invalid scenario bounds"
    );
    ensure!(
        scenario.commands.windows(2).all(|w| w[0].tick <= w[1].tick)
            && scenario.commands.iter().all(|c| c.tick <= scenario.until),
        "invalid command timing"
    );
    let initial = Simulation::new(State::new(scenario.config.clone())?);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[1])?;
    let mut sim = initial.clone();
    let mut records: Vec<Record<Action, Event>> = vec![];
    let mut frames = vec![];
    let mut commands = scenario.commands.iter().peekable();
    let mut minimum_gap = sim.state().minimum_gap_m();
    let mut max_moving = 0;
    for tick in 0..=scenario.until {
        let (next, record) = sim
            .propose::<TaxiModel>(tick, Action::Advance)
            .map_err(|e| anyhow::anyhow!("advance: {e:?}"))?;
        sim = next;
        records.push(record);
        while commands.peek().is_some_and(|c| c.tick == tick) {
            let (next, record) = sim
                .propose::<TaxiModel>(tick, commands.next().unwrap().action.clone())
                .map_err(|e| anyhow::anyhow!("instruction: {e:?}"))?;
            sim = next;
            records.push(record);
        }
        if let Some(gap) = sim.state().minimum_gap_m() {
            minimum_gap = Some(minimum_gap.unwrap_or(gap).min(gap));
        }
        let snapshot = sim.state().snapshot();
        max_moving = max_moving.max(
            snapshot
                .aircraft
                .values()
                .filter(|f| f.speed_mps > 0.1)
                .count(),
        );
        frames.push(snapshot);
    }
    let mut replay = initial;
    for record in &records {
        replay = replay
            .replay::<TaxiModel>(record)
            .map_err(|e| anyhow::anyhow!("replay: {e:?}"))?;
    }
    ensure!(sim == replay, "replay mismatch");
    let final_state = sim.state().snapshot();
    let summary = serde_json::json!({"final_tick":sim.tick(),"elapsed_seconds":sim.tick() as f64*scenario.config.step_seconds,
        "minimum_nose_tail_gap_m":minimum_gap,"maximum_simultaneously_moving":max_moving,
        "stopped":final_state.aircraft.values().filter(|f|f.speed_mps==0.0).count(),
        "queued":final_state.aircraft.values().filter(|f|f.status==Status::Queued).count(),"replay_verified":true,"final_aircraft":final_state.aircraft});
    serde_json::to_writer_pretty(
        &mut file,
        &serde_json::json!({"scenario":scenario,"summary":summary,"records":records,"frames":frames}),
    )?;
    file.write_all(b"\n")?;
    println!("{}", summary);
    Ok(())
}
