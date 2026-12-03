//! Compare a bounded model-controlled run with the deterministic baseline.
use serde_json::{json, Value};
use shadow_tower::operations::Scenario;
use shadow_tower::operations_benchmark::{run, INSTRUCTION};
use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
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
    let endpoint = std::env::var("SHADOW_LLM_ENDPOINT")?;
    let url = reqwest::Url::parse(&endpoint)?;
    anyhow::ensure!(
        url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
        "endpoint requires HTTPS or loopback HTTP"
    );
    anyhow::ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "endpoint must not contain credentials, query or fragment"
    );
    let model = std::env::var("SHADOW_LLM_MODEL")?;
    anyhow::ensure!(!model.trim().is_empty(), "model is empty");
    let tokens: u32 = std::env::var("SHADOW_LLM_MAX_TOKENS")
        .unwrap_or_else(|_| "1024".into())
        .parse()?;
    anyhow::ensure!(
        (128..=4096).contains(&tokens),
        "max tokens must be 128..=4096"
    );
    let key = std::env::var("SHADOW_LLM_KEY").ok();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    // Reserve the artifact before spending any model calls. Never overwrite.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output.ok_or_else(|| anyhow::anyhow!("--output NEW_FILE is required"))?)?;
    let responses = Arc::new(Mutex::new(Vec::<Value>::new()));
    let audit = responses.clone();
    let request_model = model.clone();
    let result = run(scenario, until, max_calls, move |observation| {
        let client=client.clone(); let endpoint=endpoint.clone(); let model=request_model.clone();
        let key=key.clone(); let audit=audit.clone();
        async move {
            eprintln!("Agent decision at tick {}", observation["tick"]);
            let mut request=client.post(endpoint).json(&json!({"model":model,"temperature":0,
                "max_tokens":tokens,"response_format":{"type":"json_object"},
                "messages":[{"role":"system","content":INSTRUCTION},{"role":"user","content":observation.to_string()}]}));
            if let Some(key)=key { request=request.bearer_auth(key); }
            let response=request.send().await?;
            let status=response.status();
            if !status.is_success() {
                audit.lock().unwrap().push(json!({"http_status":status.as_u16()}));
                anyhow::bail!("provider HTTP error");
            }
            let body: Value=response.json().await?;
            audit.lock().unwrap().push(body.clone());
            anyhow::ensure!(body["choices"][0]["finish_reason"] == "stop", "provider did not finish normally");
            Ok(body["choices"][0]["message"]["content"].as_str()
                .ok_or_else(|| anyhow::anyhow!("missing response content"))?.to_string())
        }
    }).await?;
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
