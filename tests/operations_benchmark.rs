use serde_json::json;
use shadow_tower::operations::Scenario;
use shadow_tower::operations_benchmark::run;
fn scenario() -> Scenario {
    serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap()
}

#[tokio::test]
async fn identical_policy_matches_baseline_and_replays() {
    let result=run(scenario(),1000,32,|input| async move {
        Ok(json!({"order":(0..input["pending_requests"].as_array().unwrap().len()).collect::<Vec<_>>(),"reason":"stable order"}).to_string())
    }).await.unwrap();
    assert_eq!(result.agent_journal, result.baseline_journal);
    assert!(result.agent.complete);
    assert_eq!(result.agent.final_tick, 44);
    assert_eq!(result.agent.resolved_wait_ticks, 10);
    assert_eq!(result.agent.held_requests, 3);
}
#[tokio::test]
async fn invalid_replies_and_provider_failure_preserve_replayable_incomplete_evidence() {
    for reply in [
        "not json",
        r#"{"order":[99],"reason":"bad index"}"#,
        r#"{"order":[0,0],"reason":"duplicate"}"#,
        r#"{"order":[0],"reason":"extra","advance":100}"#,
    ] {
        let result = run(scenario(), 1000, 32, |_| async { Ok(reply.to_string()) })
            .await
            .unwrap();
        assert_eq!(result.stop_reason, "invalid_reply");
        assert!(!result.agent.complete);
        assert_eq!(result.agent.accepted_clearances, 0);
        assert!(result.agent_journal.replay().is_ok());
        assert_eq!(result.exchanges[0].reply.as_deref(), Some(reply));
    }
    let result = run(scenario(), 1000, 32, |_| async {
        anyhow::bail!("secret provider detail")
    })
    .await
    .unwrap();
    assert_eq!(result.stop_reason, "provider_error");
    assert!(!serde_json::to_string(&result)
        .unwrap()
        .contains("secret provider detail"));
}
#[tokio::test]
async fn voluntary_waits_are_bounded_and_never_credited_as_completion() {
    let result = run(scenario(), 1000, 3, |_| async {
        Ok(r#"{"order":[],"reason":"wait"}"#.into())
    })
    .await
    .unwrap();
    assert_eq!(result.stop_reason, "call_limit");
    assert_eq!(result.exchanges.len(), 3);
    assert_eq!(result.agent.parked_flights, 0);
    assert_eq!(result.agent.accepted_clearances, 0);
    let result = run(scenario(), 0, 3, |_| async {
        Ok(r#"{"order":[],"reason":"wait"}"#.into())
    })
    .await
    .unwrap();
    assert_eq!(result.stop_reason, "horizon");
    assert!(!result.agent.complete);
}

#[test]
fn stronger_baseline_skips_conflicts_and_suite_retains_impossible_case() {
    use shadow_tower::operations::{run_resource_aware, run_scripted, Attempt};
    for name in [
        "original",
        "simultaneous",
        "late-release",
        "three-flight",
        "impossible",
    ] {
        let scenario: Scenario = serde_json::from_slice(
            &std::fs::read(format!("config/benchmarks/{name}.json")).unwrap(),
        )
        .unwrap();
        let (naive, _) = run_scripted(scenario.clone(), 120).unwrap();
        let (aware, journal) = run_resource_aware(scenario, 120).unwrap();
        assert_eq!(naive.state(), aware.state(), "{name}");
        assert_eq!(naive.tick(), aware.tick(), "{name}");
        assert_eq!(aware.state().complete(), name != "impossible", "{name}");
        assert!(journal
            .attempts
            .iter()
            .all(|a| matches!(a, Attempt::Accepted { .. })));
        assert_eq!(journal.replay().unwrap(), aware);
    }
}

#[tokio::test]
async fn observer_failure_prevents_calls_and_preserves_valid_checkpoints() {
    use shadow_tower::operations_benchmark::run_observed;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let result = run_observed(
        scenario(),
        1000,
        24,
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            async { Ok("{}".into()) }
        },
        |journal, _, _| async move {
            journal.replay()?;
            anyhow::bail!("disk full")
        },
    )
    .await;
    assert!(result.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let seen = Arc::new(AtomicUsize::new(0));
    let counter = seen.clone();
    let result=run_observed(scenario(),1000,24,|input|async move{
        Ok(json!({"order":(0..input["pending_requests"].as_array().unwrap().len()).collect::<Vec<_>>(),"reason":"test"}).to_string())
    },move|journal,_,_|{counter.fetch_add(1,Ordering::SeqCst);async move{journal.replay()?;Ok(())}}).await.unwrap();
    assert!(result.agent.complete);
    assert!(seen.load(Ordering::SeqCst) > result.exchanges.len());
}
