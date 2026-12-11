//! Inspect relationships or a historical clearance without changing the run.
use shadow_tower::operations::{Journal, Permission};
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        args.len() == 1 || args.len() == 4 || (args.len() == 5 && args[4] == "--before-clearances"),
        "usage: airport_graph JOURNAL.json [TICK FLIGHT PERMISSION [--before-clearances]]"
    );
    let journal: Journal = serde_json::from_slice(&std::fs::read(&args[0])?)?;
    let finished = journal.replay()?;
    if args.len() == 1 {
        println!(
            "{}",
            serde_json::to_string_pretty(&finished.state().airport_graph().summary())?
        );
    } else {
        let tick = args[1].parse()?;
        let permission: Permission =
            serde_json::from_value(serde_json::Value::String(args[3].clone()))?;
        let sim = if args.len() == 5 {
            journal.replay_before_clearances(tick)?
        } else {
            journal.replay_at(tick)?
        };
        println!(
            "{}",
            serde_json::to_string_pretty(
                &sim.state().assess_clearance(tick, &args[2], permission)
            )?
        );
    }
    Ok(())
}
