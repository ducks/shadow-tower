use shadow_tower::{
    controller_actions::{Availability, Catalog},
    operations::{Action, Permission},
};
use std::path::Path;

fn catalog() -> Catalog {
    Catalog::load(Path::new("config/controller/actions.json")).unwrap()
}
#[test]
fn pending_requests_get_only_their_implemented_definitions() {
    let catalog = catalog();
    let requests = vec![
        Action::Clear {
            flight_id: "A".into(),
            permission: Permission::TaxiOut,
        },
        Action::Clear {
            flight_id: "B".into(),
            permission: Permission::TaxiOut,
        },
        Action::Clear {
            flight_id: "ARRIVAL".into(),
            permission: Permission::Hold,
        },
    ];
    let offered = catalog.for_requests(&requests);
    assert_eq!(offered.len(), 2);
    assert_eq!(offered["taxi_out"].inputs, ["flight_id"]);
    assert!(offered["hold"]
        .constraints
        .iter()
        .any(|s| s.contains("AIRBORNE")));
    assert!(!offered.contains_key("follow"));
    assert_eq!(
        catalog.actions["follow"].availability,
        Availability::Planned
    );
    assert!(catalog.for_requests(&[]).is_empty());
}
#[test]
fn configuration_cannot_promote_or_alias_unimplemented_actions() {
    let mut c = catalog();
    let follow = c.actions.get_mut("follow").unwrap();
    follow.availability = Availability::Implemented;
    follow.permission = Some(Permission::TaxiOut);
    follow.missing_capability = None;
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.actions.get_mut("taxi_out").unwrap().permission = Some(Permission::Takeoff);
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.actions
        .get_mut("taxi_out")
        .unwrap()
        .inputs
        .push("leader_id".into());
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.actions.remove("taxi_out");
    assert!(c.validate().is_err());
    for permission in [
        "follow",
        "hold_position",
        "hold_short",
        "continue_taxi",
        "cross_runway",
    ] {
        assert!(serde_json::from_value::<Action>(serde_json::json!({
            "kind":"clear", "flight_id":"A", "permission":permission
        }))
        .is_err());
    }
}
#[test]
fn validates_guidance_and_source_references() {
    let mut c = catalog();
    c.actions
        .get_mut("taxi_out")
        .unwrap()
        .source_refs
        .push("missing".into());
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.actions.get_mut("hold").unwrap().purpose.clear();
    assert!(c.validate().is_err());
    let mut c = catalog();
    c.actions.get_mut("follow").unwrap().missing_capability = None;
    assert!(c.validate().is_err());
}
#[test]
fn external_guidance_loads_without_changing_engine_binding() {
    let mut c = catalog();
    c.actions.get_mut("taxi_out").unwrap().use_when = "External test guidance".into();
    let path =
        std::env::temp_dir().join(format!("shadow-action-catalog-{}.json", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    serde_json::to_writer(&mut file, &c).unwrap();
    drop(file);
    let loaded = Catalog::load(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        loaded.actions["taxi_out"].use_when,
        "External test guidance"
    );
    assert_eq!(
        loaded.actions["taxi_out"].permission,
        Some(Permission::TaxiOut)
    );
}
