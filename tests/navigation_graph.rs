use shadow_tower::{
    navigation_graph::EdgeKind,
    operations::{Scenario, State},
    operations_graph::NodeKind,
    procedures::Context,
};
use std::collections::BTreeSet;
fn scenario() -> Scenario {
    let mut s: Scenario =
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
    s.runway = "10L".into();
    s.procedures = Some(
        Context::load(std::path::Path::new(
            "config/procedures/kpdx-route-intent.json",
        ))
        .unwrap(),
    );
    s
}
#[test]
fn ground_and_air_share_one_connected_graph_without_fake_coordinates() {
    let state = State::from_scenario(&scenario()).unwrap();
    let graph = state.airport_graph();
    assert_eq!(graph.version, 2);
    assert_eq!(graph.published_paths.len(), 2);
    assert_eq!(
        graph.flight_routes["FLIGHT_A"].departure,
        graph.flight_routes["FLIGHT_B"].departure
    );
    // Shared route nodes are not copied per aircraft.
    assert_eq!(
        graph.nodes.values().filter(|n| n.label == "RIVRR").count(),
        1
    );
    let sid = &graph.published_paths["D/LAVAA7/4/RW10L"];
    let first = &graph.edges[&sid.edges[0]];
    assert_eq!(first.from, "runway/10L");
    assert_eq!(
        graph.nodes[&first.to].kind,
        NodeKind::InstructionTermination
    );
    assert!(graph.nodes[&first.to].position.is_none());
    assert!(
        matches!(&first.kind, EdgeKind::ProcedureLeg(leg) if leg.path_terminator=="VI" && leg.guidance=="requires_implementation")
    );
    for path in graph.published_paths.values() {
        for pair in path.edges.windows(2) {
            assert_eq!(graph.edges[&pair[0]].to, graph.edges[&pair[1]].from);
        }
    }
    // Topological connectedness, deliberately not a claim of a flyable directed route.
    let mut seen = BTreeSet::from(["stand/A".to_string()]);
    loop {
        let old = seen.len();
        for e in graph.edges.values() {
            assert!(graph.nodes.contains_key(&e.from) && graph.nodes.contains_key(&e.to));
            if seen.contains(&e.from) || seen.contains(&e.to) {
                seen.insert(e.from.clone());
                seen.insert(e.to.clone());
            }
        }
        if old == seen.len() {
            break;
        }
    }
    for node in graph
        .nodes
        .values()
        .filter(|n| n.kind != NodeKind::CoarseSurface)
    {
        assert!(seen.contains(&node.id), "disconnected {}", node.id);
    }
}
#[test]
fn approach_reaches_physical_threshold_and_keeps_missed_suffix_distinct() {
    let state = State::from_scenario(&scenario()).unwrap();
    let graph = state.airport_graph();
    let approach = &graph.published_paths["F/R10LY/R/"];
    let runway_leg = &graph.edges[&approach.edges[3]];
    assert_eq!(graph.nodes[&runway_leg.to].kind, NodeKind::RunwayThreshold);
    assert!(graph.nodes[&runway_leg.to].position.is_some());
    assert!(graph.edges.values().any(|e| e.from == runway_leg.to
        && e.to == "runway/10L"
        && matches!(e.kind, EdgeKind::RunwayThreshold)));
    for id in &approach.edges[4..] {
        assert!(
            matches!(&graph.edges[id].kind, EdgeKind::ProcedureLeg(leg) if leg.guidance=="missed_approach_requires_clearance")
        );
    }
    assert!(
        matches!(&graph.edges[&approach.edges[0]].kind, EdgeKind::ProcedureLeg(leg) if leg.altitude_description=="+" && leg.altitude_1_ft_or_fl=="03000")
    );
    let summary = serde_json::to_string(&graph.summary()).unwrap();
    assert!(!summary.contains("raw_record"));
    assert!(summary.len() < 30000);
}
