//! Compare a bounded model-controlled run with the deterministic baseline.
use serde_json::{json, Value};
use shadow_tower::operations::Scenario;
use shadow_tower::operations_benchmark::run;
use shadow_tower::operations_controller::Controller;
use std::{
    io::Write,
    sync::{Arc, Mutex},
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut scenario_path = None;
    let mut output = None;
    let mut until = 1000;
    let mut max_calls = 32;
    while let Some(arg) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| anyhow::anyhow!("missing value for {arg}"))?;
        match arg.as_str() {
            "--scenario" => scenario_path = Some(value),
            "--output" => output = Some(value),
            "--until" => until = value.parse()?,
            "--max-calls" => max_calls = value.parse()?,
            _ => anyhow::bail!("usage: airport_agent --output NEW_FILE [--scenario FILE] [--until TICK] [--max-calls N]"),
        }
    }
    let scenario: Scenario = match scenario_path {
        Some(path) => serde_json::from_slice(&std::fs::read(path)?)?,
        None => serde_json::from_str(include_str!("../config/two-flight-schedule.json"))?,
    };
    let controller = Controller::from_env()?.with_instruction(
        shadow_tower::operations_benchmark::instruction_for(&scenario),
    );
    let model = controller.model.clone();
    let tokens = controller.max_tokens;
    // Reserve the artifact before spending any model calls. Never overwrite.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output.ok_or_else(|| anyhow::anyhow!("--output NEW_FILE is required"))?)?;
    let responses = Arc::new(Mutex::new(Vec::<Value>::new()));
    let audit = responses.clone();
    let result = run(scenario, until, max_calls, move |observation| {
        let controller = controller.clone();
        let audit = audit.clone();
        async move {
            eprintln!("Agent decision at tick {}", observation["tick"]);
            let body = controller.complete(observation).await?;
            audit.lock().unwrap().push(body.clone());
            Controller::reply(&body)
        }
    })
    .await?;
    let artifact = json!({"benchmark":result,"provider":{"model":model,"max_tokens":tokens,"temperature":0,
        "responses":*responses.lock().unwrap()}});
    serde_json::to_writer_pretty(&mut file, &artifact)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    println!("Baseline: {}", serde_json::to_string(&result.baseline)?);
    println!(
        "Resource-aware: {}",
        serde_json::to_string(&result.resource_aware_baseline)?
    );
    println!("Agent:    {}", serde_json::to_string(&result.agent)?);
    println!(
        "Stopped: {}; calls: {}; all three journals replay verified",
        result.stop_reason,
        result.exchanges.len()
    );
    anyhow::ensure!(
        result.agent.complete,
        "agent run incomplete; evidence saved in output artifact"
    );
    Ok(())
}
