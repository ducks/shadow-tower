//! Run or replay a synthetic multi-flight resource-coordination experiment.
use shadow_tower::operations::{run_scripted, Attempt, EventKind, Journal, Scenario};
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut scenario_path: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut replay: Option<PathBuf> = None;
    let mut until: Option<u64> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scenario" => scenario_path = Some(args.next().ok_or_else(|| anyhow::anyhow!("missing scenario path"))?.into()),
            "--output" => output = Some(args.next().ok_or_else(|| anyhow::anyhow!("missing output path"))?.into()),
            "--replay" => replay = Some(args.next().ok_or_else(|| anyhow::anyhow!("missing journal path"))?.into()),
            "--until" => until = Some(args.next().ok_or_else(|| anyhow::anyhow!("missing final tick"))?.parse()?),
            _ => anyhow::bail!("usage: airport_schedule [--scenario FILE] [--until TICK] [--output NEW_FILE] | --replay FILE"),
        }
    }
    let (sim, journal) = if let Some(path) = replay {
        anyhow::ensure!(
            scenario_path.is_none() && output.is_none() && until.is_none(),
            "replay uses the journal's own scenario and recorded timeline"
        );
        let journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
        (journal.replay()?, journal)
    } else {
        let scenario: Scenario = match scenario_path {
            Some(path) => serde_json::from_slice(&std::fs::read(path)?)?,
            None => serde_json::from_str(include_str!("../config/two-flight-schedule.json"))?,
        };
        let result = run_scripted(scenario, until.unwrap_or(1000))?;
        anyhow::ensure!(result.1.replay()? == result.0, "run did not replay exactly");
        if let Some(path) = output {
            // Never silently replace an existing experiment artifact.
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            serde_json::to_writer_pretty(file, &result.1)?;
        }
        result
    };
    for attempt in &journal.attempts {
        match attempt {
            Attempt::Held {
                tick,
                action,
                reason,
            } => println!("tick {tick}: HOLD {action:?}: {reason:?}"),
            Attempt::Accepted { record } => {
                for event in &record.events {
                    if let EventKind::ClearanceAccepted {
                        permission,
                        wait_ticks,
                    } = event.kind
                    {
                        println!(
                            "tick {}: {} {permission:?} accepted (waited {wait_ticks} ticks)",
                            event.tick, event.flight_id
                        );
                    }
                }
            }
        }
    }
    println!(
        "Final tick: {}; completed: {}; runway: {:?}; surface: {:?}",
        sim.tick(),
        sim.state().complete(),
        sim.state().runway_owner(),
        sim.state().surface_owner()
    );
    if let Some(deadlock) = sim.state().taxi_deadlock() {
        println!(
            "Rolling taxi deadlock {}",
            serde_json::to_string(&deadlock)?
        );
    }
    for (id, flight) in sim.state().flights() {
        println!(
            "{id}: {:?}, destination {}",
            flight.phase(),
            flight.plan().destination_stand
        );
    }
    anyhow::ensure!(
        sim.state().complete(),
        "schedule incomplete; inspect held decisions and resource owners"
    );
    Ok(())
}
