use serde_json::{json, Value};
use shadow_tower::{
    operations::Scenario,
    operations_benchmark::{run, GRAPH_INSTRUCTION},
};
fn scenario() -> Scenario {
    let mut scenario: Scenario =
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
    scenario.version = 2;
    let mut sections = vec![];
    let mut flights = serde_json::Map::new();
    for f in &mut scenario.flights {
        f.release_tick = 0;
        let mut routes = serde_json::Map::new();
        for (name, first, second) in [
            ("departure", f.durations.pushback, f.durations.taxi_out),
            ("arrival", f.durations.runway_exit, f.durations.taxi_in),
        ] {
            let id = format!("{}/{name}", f.id);
            sections.push(json!({"id":id,"clearance_width_m":10}));
            routes.insert(name.into(),json!({"spans":[[id,0,first+second]],"stages":[(0..=first).collect::<Vec<_>>(),(first..=first+second).collect::<Vec<_>>()]}));
        }
        flights.insert(f.id.clone(), Value::Object(routes));
    }
    scenario.surface=Some(serde_json::from_value(json!({"dimensions":{"length_m":1,"wingspan_m":1},"margin_m":0,"sections":sections,"flights":flights})).unwrap());
    scenario
}
fn choose(input: &Value) -> String {
    assert_eq!(input["schema"], "airport_graph_v4");
    assert_eq!(input["action_catalog_version"], 1);
    let definitions = input["action_definitions"].as_object().unwrap();
    for request in input["pending_requests"].as_array().unwrap() {
        let permission = request["permission"].as_str().unwrap();
        assert_eq!(definitions[permission]["permission"], permission);
        assert_eq!(definitions[permission]["availability"], "implemented");
    }
    assert!(!definitions.contains_key("follow"));
    assert!(!definitions.contains_key("hold_position"));
    assert!(input.get("state").is_none());
    assert!(input.get("ground_progress").is_some());
    assert!(serde_json::to_vec(input).unwrap().len() <= 65536);
    let checks = input["clearance_checks"].as_array().unwrap();
    for check in checks {
        assert!(check.get("relationships").is_none());
        assert!(check.get("downstream_relationships").is_none());
        for key in ["movement_id", "downstream_movement_id"] {
            if let Some(id) = check[key].as_str() {
                assert!(input["airport_graph"]["movements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m["id"] == id));
                assert!(input["airport_graph"]["relationships"].get(id).is_some());
            }
        }
    }
    assert!(
        checks.iter().any(|c| c["allowed"] == true),
        "called model with no available clearance"
    );
    // A transparent reference policy: one available request per decision.
    let index = checks.iter().position(|c| c["allowed"] == true).unwrap();
    json!({"order":[index],"reason":"first available graph-checked request"}).to_string()
}
#[tokio::test]
async fn graph_observations_complete_with_bounded_calls_and_exact_audit() {
    let result = run(
        scenario(),
        1000,
        24,
        |input| async move { Ok(choose(&input)) },
    )
    .await
    .unwrap();
    assert!(result.agent.complete);
    assert_eq!(result.instruction, GRAPH_INSTRUCTION);
    assert!(result
        .action_catalog
        .as_ref()
        .unwrap()
        .actions
        .contains_key("follow"));
    assert_eq!(result.version, 3);
    assert_eq!(result.agent.accepted_clearances, 10);
    assert_eq!(result.agent.held_requests, 0);
    assert_eq!(result.exchanges.len(), 10);
    assert!(result.agent_journal.replay().unwrap().state().complete());
    assert!(result.exchanges.iter().all(|e| e.reply.is_some()));
}
#[tokio::test]
async fn graph_failure_and_idle_waits_stop_without_fallback() {
    let invalid = run(scenario(), 1000, 24, |_| async {
        Ok("{\"order\":[999],\"reason\":\"invalid\"}".into())
    })
    .await
    .unwrap();
    assert_eq!(invalid.stop_reason, "invalid_reply");
    assert_eq!(invalid.agent.accepted_clearances, 0);
    let failed = run(scenario(), 1000, 24, |_| async {
        anyhow::bail!("private provider detail")
    })
    .await
    .unwrap();
    assert_eq!(failed.stop_reason, "provider_error");
    assert_eq!(failed.exchanges.len(), 1);
    let wait = run(scenario(), 1000, 3, |_| async {
        Ok("{\"order\":[],\"reason\":\"wait\"}".into())
    })
    .await
    .unwrap();
    assert_eq!(wait.stop_reason, "call_limit");
    assert_eq!(wait.exchanges.len(), 3);
    assert!(!wait.agent.complete);
}
#[tokio::test]
async fn graph_resource_deadlock_stops_without_useless_model_calls() {
    let mut input = scenario();
    for f in &mut input.flights {
        f.destination_stand = "A".into();
    }
    let result = run(input, 1000, 24, |input| async move { Ok(choose(&input)) })
        .await
        .unwrap();
    assert_eq!(result.stop_reason, "resource_deadlock");
    assert_eq!(result.agent.parked_flights, 1);
    assert!(result.exchanges.len() < 24);
    assert!(result.agent_journal.replay().is_ok());
}

#[tokio::test]
async fn individually_allowed_requests_are_revalidated_in_batch_order() {
    let result=run(scenario(),1000,24,|input|async move {
        let order=input["clearance_checks"].as_array().unwrap().iter().enumerate().filter(|(_,c)|c["allowed"]==true).map(|(i,_)|i).collect::<Vec<_>>();
        Ok(json!({"order":order,"reason":"deliberately submit individually allowed requests together"}).to_string())
    }).await.unwrap();
    assert!(result.agent.complete);
    assert!(
        result.agent.held_requests > 0,
        "competing runway requests should not both be granted"
    );
    assert!(result.agent_journal.replay().is_ok());
}

#[tokio::test]
async fn published_routes_reach_controller_without_raw_record_bloat() {
    let mut input = scenario();
    input.runway = "10L".into();
    input.procedures = Some(
        shadow_tower::procedures::Context::load(std::path::Path::new(
            "config/procedures/kpdx-route-intent.json",
        ))
        .unwrap(),
    );
    let result = run(input, 1000, 24, |input| async move {
        assert_eq!(
            input["published_routes"]["status"],
            "reference_intent_only_not_executed"
        );
        assert_eq!(
            input["published_routes"]["flight_routes"]["FLIGHT_A"]["departure"],
            "D/LAVAA7/4/RW10L"
        );
        assert!(!input["published_routes"].to_string().contains("raw_record"));
        Ok(choose(&input))
    })
    .await
    .unwrap();
    assert!(result.agent.complete);
    assert!(result.agent_journal.replay().unwrap().state().complete());
}

#[tokio::test]
async fn departure_controller_finishes_without_landing_requests() {
    let mut input = scenario();
    input.runway = "10L".into();
    for flight in &mut input.flights {
        flight.kind = shadow_tower::operations::FlightKind::Departure;
    }
    input.procedures = Some(
        shadow_tower::procedures::Context::load(std::path::Path::new(
            "config/procedures/kpdx-departure-intent.json",
        ))
        .unwrap(),
    );
    let result = run(input, 1000, 24, |observation| async move {
        assert_eq!(
            observation["published_routes"]["status"],
            "departure_profiles_configured"
        );
        for request in observation["pending_requests"].as_array().unwrap() {
            assert_ne!(request["permission"], "land");
        }
        Ok(choose(&observation))
    })
    .await
    .unwrap();
    assert!(result.agent.complete);
    assert_eq!(result.agent.departed_flights, 2);
    assert_eq!(result.agent.accepted_clearances, 6);
    assert_eq!(result.agent.parked_flights, 0);
    assert!(result.agent_journal.replay().unwrap().state().complete());
}

#[tokio::test]
async fn compact_relationships_preserve_both_directions_of_every_conflict() {
    let s = scenario();
    let state = shadow_tower::operations::State::from_scenario(&s).unwrap();
    let full = &state.airport_graph().relationships;
    let result = run(s, 1000, 24, |input| async move { Ok(choose(&input)) })
        .await
        .unwrap();
    let compact = result.exchanges[0].observation["airport_graph"]["relationships"]
        .as_object()
        .unwrap();
    assert_eq!(
        compact
            .values()
            .map(|v| v.as_array().unwrap().len())
            .sum::<usize>()
            * 2,
        full.values().map(Vec::len).sum::<usize>()
    );
    for (source, relations) in full {
        for relation in relations {
            let (first, second) = if source < &relation.other_movement {
                (source, &relation.other_movement)
            } else {
                (&relation.other_movement, source)
            };
            assert!(compact[first]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["other_movement"] == *second
                    && r["kind"] == serde_json::to_value(&relation.kind).unwrap()
                    && r["shared_count"] == relation.shared_count));
        }
    }
}
