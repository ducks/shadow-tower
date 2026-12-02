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
