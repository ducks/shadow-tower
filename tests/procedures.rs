use shadow_tower::procedures::{Catalog, Context, Guidance};
fn catalog() -> Catalog {
    let c: Catalog =
        serde_json::from_str(include_str!("../config/procedures/kpdx-2612.json")).unwrap();
    c.validate().unwrap();
    c
}
#[test]
fn real_sid_preserves_intercept_and_order() {
    let c = catalog();
    let b = c.branch("D/LAVAA7/4/RW10L").unwrap();
    assert!(matches!(
        b.guidance(0),
        Guidance::RequiresImplementation {
            path_terminator: "VI"
        }
    ));
    assert!(matches!(
        b.guidance(1),
        Guidance::RequiresImplementation {
            path_terminator: "CF"
        }
    ));
    assert_eq!(
        b.legs
            .iter()
            .filter_map(|l| l.fix.as_ref().map(|f| f.id.as_str()))
            .collect::<Vec<_>>(),
        ["RIVRR", "COSUG", "OKKOR", "LAVAA"]
    );
    assert_eq!(b.legs[0].magnetic_course, "1030");
    assert_eq!(b.legs[1].magnetic_course, "0822");
}
#[test]
fn approach_preserves_restrictions_continuations_and_missed_boundary() {
    let c = catalog();
    let b = c.branch("F/R10LY/R/").unwrap();
    assert_eq!(b.legs[0].fix.as_ref().unwrap().id, "BUXOM");
    assert!((b.legs[0].fix.as_ref().unwrap().latitude_deg - 45.697575).abs() < 1e-6);
    assert_eq!(b.legs[0].altitude_description, "+");
    assert_eq!(b.legs[0].altitude_1, "03000");
    assert_eq!(b.legs[1].altitude_1, "02900");
    assert_eq!(b.legs[2].altitude_1, "02000");
    assert_eq!(b.legs[2].continuations.len(), 1);
    assert!(matches!(b.guidance(3), Guidance::TrackToFix {fix} if fix.id == "RW10L"));
    for i in 4..7 {
        assert!(matches!(
            b.guidance(i),
            Guidance::MissedApproachRequiresClearance
        ));
    }
}
#[test]
fn invalid_routes_and_assignments_fail_closed() {
    let mut c = catalog();
    c.branches[0].legs[1].fix = None;
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.branches[0].legs.swap(0, 1);
    assert!(c.validate().is_err());
    assert!(catalog().branch("invented").is_err());
    let mut context = Context::load(std::path::Path::new(
        "config/procedures/kpdx-route-intent.json",
    ))
    .unwrap();
    let scenario: shadow_tower::operations::Scenario =
        serde_json::from_str(include_str!("../config/two-flight-schedule.json")).unwrap();
    assert!(context.validate(&scenario.flights, "28L").is_err());
    context.flight_routes.clear();
    assert!(context.validate(&scenario.flights, "10L").is_err());
}
#[test]
fn observation_is_compact_and_does_not_claim_execution() {
    let context = Context::load(std::path::Path::new(
        "config/procedures/kpdx-route-intent.json",
    ))
    .unwrap();
    let value = context.observation();
    assert_eq!(value["status"], "reference_intent_only_not_executed");
    let text = serde_json::to_string(&value).unwrap();
    assert!(!text.contains("raw_record"));
    assert!(text.len() < 8000);
    assert!(text.contains("RIVRR") && text.contains("BUXOM"));
}
