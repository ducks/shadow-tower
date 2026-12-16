use shadow_tower::surface::{Dimensions, Leg, Section, Tracker};

fn tracker() -> Tracker {
    Tracker::new(
        ["a", "b", "junction", "exit-a", "exit-b"]
            .map(|id| Section {
                id: id.into(),
                clearance_width_m: 60.0,
            })
            .to_vec(),
    )
    .unwrap()
}
fn route(ids: &[&str]) -> Vec<Leg> {
    ids.iter()
        .map(|id| Leg {
            section: (*id).into(),
            length_m: 100.0,
        })
        .collect()
}
fn add(t: &mut Tracker, id: &str, ids: &[&str]) {
    t.add_aircraft(
        id,
        route(ids),
        Dimensions {
            length_m: 40.0,
            wingspan_m: 36.0,
        },
        2.0,
    )
    .unwrap();
}

#[test]
fn parallel_taxi_and_atomic_intersection_reservations() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "exit-a"]);
    add(&mut t, "B", &["b", "junction", "exit-b"]);
    t.advance("A", 50.0).unwrap();
    t.advance("B", 50.0).unwrap();
    t.reserve_to("A", 250.0).unwrap();
    let before = t.snapshot();
    assert_eq!(
        before.sections["junction"].reserved_by.as_deref(),
        Some("A")
    );
    assert_eq!(before.sections["junction"].occupied_by, None);
    assert!(t.reserve_to("B", 250.0).is_err());
    assert_eq!(t.snapshot(), before);
    assert_eq!(before.sections["exit-b"].reserved_by, None);
    t.advance("A", 222.0).unwrap(); // tail + margin touches junction end
    assert_eq!(
        t.snapshot().sections["junction"].occupied_by.as_deref(),
        Some("A")
    );
    assert!(t.reserve_to("B", 250.0).is_err());
    t.advance("A", 222.001).unwrap();
    t.reserve_to("B", 250.0).unwrap();
    t.advance("B", 150.0).unwrap();
    assert_eq!(
        t.snapshot().sections["junction"].occupied_by.as_deref(),
        Some("B")
    );
}

#[test]
fn cannot_skip_sections_or_release_an_occupied_section() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "exit-a"]);
    let before = t.snapshot();
    assert!(t.advance("A", 400.0).is_err());
    assert!(t.finish("A").is_err());
    assert_eq!(t.snapshot(), before);
    t.reserve_to("A", 400.0).unwrap();
    t.advance("A", 100.0).unwrap();
    t.reserve_to("A", 100.0).unwrap(); // cancel future, retain both occupied
    let state = t.snapshot();
    assert_eq!(state.aircraft["A"].reserved, state.aircraft["A"].occupied);
    assert_eq!(state.sections["exit-a"].reserved_by, None);
    assert!(t.advance("A", 400.0).is_err());
    t.reserve_to("A", 400.0).unwrap();
    t.advance("A", 322.0).unwrap();
    assert!(t.finish("A").is_err());
    t.advance("A", 322.001).unwrap();
    t.finish("A").unwrap();
    assert!(t
        .snapshot()
        .sections
        .values()
        .all(|c| c.reserved_by.is_none() && c.occupied_by.is_none()));
}

#[test]
fn opposing_routes_share_ids_and_do_not_pass_through_each_other() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "b"]);
    add(&mut t, "B", &["b", "junction", "a"]);
    t.reserve_to("A", 150.0).unwrap();
    assert!(t.reserve_to("B", 150.0).is_err());
    let before = t.snapshot();
    assert!(t.reserve_to("A", 400.0).is_err()); // B still occupies the far end
    assert_eq!(t.snapshot(), before);
    // Tracker enforces exclusion; choosing an escape/avoiding deadlock is policy.
}

#[test]
fn rejects_invalid_input_without_mutation() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "exit-a"]);
    let before = t.snapshot();
    for progress in [f64::NAN, f64::INFINITY, -1.0] {
        assert!(t.advance("A", progress).is_err());
        assert!(t.reserve_to("A", progress).is_err());
    }
    let dims = Dimensions {
        length_m: 40.0,
        wingspan_m: 36.0,
    };
    for ids in [vec!["b", "b"], vec!["missing"], vec![]] {
        assert!(t.add_aircraft("B", route(&ids), dims, 0.0).is_err());
    }
    assert!(t.add_aircraft("B", route(&["a"]), dims, 0.0).is_err());
    assert!(t.add_aircraft("B", route(&["b"]), dims, f64::NAN).is_err());
    assert!(t
        .add_aircraft(
            "B",
            route(&["b"]),
            Dimensions {
                length_m: 40.0,
                wingspan_m: 61.0
            },
            0.0
        )
        .is_err());
    assert!(t.advance("unknown", 0.0).is_err());
    assert_eq!(t.snapshot(), before);
    t.advance("A", 20.0).unwrap();
    assert!(t.advance("A", 19.0).is_err());
}

#[test]
fn long_aircraft_claim_every_section_under_footprint_at_registration() {
    let mut t = tracker();
    let short = vec![
        Leg {
            section: "a".into(),
            length_m: 5.0,
        },
        Leg {
            section: "junction".into(),
            length_m: 5.0,
        },
        Leg {
            section: "exit-a".into(),
            length_m: 100.0,
        },
    ];
    t.add_aircraft(
        "A",
        short,
        Dimensions {
            length_m: 40.0,
            wingspan_m: 36.0,
        },
        0.0,
    )
    .unwrap();
    assert_eq!(t.snapshot().aircraft["A"].occupied.len(), 3);
    assert!(t
        .add_aircraft(
            "B",
            route(&["junction"]),
            Dimensions {
                length_m: 10.0,
                wingspan_m: 10.0
            },
            0.0
        )
        .is_err());
}

#[test]
fn openap_dimensions_require_valid_present_values() {
    let mut aircraft: openap_rs::Aircraft = serde_json::from_value(serde_json::json!({
        "aircraft": "test fixture", "fuselage": {"length": 37.57}, "wing": {"span": 35.8}
    }))
    .unwrap();
    let dimensions = Dimensions::from_openap(&aircraft).unwrap();
    assert_eq!(dimensions.length_m, 37.57);
    assert_eq!(dimensions.wingspan_m, 35.8);
    aircraft.wing.as_mut().unwrap().span = Some(-1.0);
    assert!(Dimensions::from_openap(&aircraft).is_err());
    aircraft.wing = None;
    assert!(Dimensions::from_openap(&aircraft).is_err());
}

#[test]
fn repeated_spans_release_past_visit_but_retain_reserved_future_visit() {
    let mut t = tracker();
    t.add_spans(
        "A",
        vec![
            ("a".into(), -10., 10.),
            ("junction".into(), 10., 20.),
            ("b".into(), 20., 100.),
            ("junction".into(), 100., 110.),
        ],
        Dimensions {
            length_m: 2.,
            wingspan_m: 2.,
        },
        0.,
    )
    .unwrap();
    t.reserve_to("A", 50.).unwrap();
    t.advance("A", 50.).unwrap();
    assert_eq!(t.snapshot().sections["junction"].reserved_by, None);
    t.reserve_to("A", 105.).unwrap();
    assert_eq!(t.snapshot().sections["junction"].occupied_by, None);
    assert_eq!(
        t.snapshot().sections["junction"].reserved_by.as_deref(),
        Some("A")
    );
    t.advance("A", 105.).unwrap();
    assert_eq!(
        t.snapshot().sections["junction"].occupied_by.as_deref(),
        Some("A")
    );
}

#[test]
fn reroute_preserves_occupied_prefix_and_releases_only_future_claims() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "exit-a"]);
    t.reserve_to("A", 250.0).unwrap();
    t.advance("A", 50.0).unwrap();
    let before = t.snapshot().aircraft["A"].clone();
    t.reroute("A", route(&["a", "b", "exit-a"])).unwrap();
    let after = t.snapshot();
    assert_eq!(after.aircraft["A"].progress_m, before.progress_m);
    assert_eq!(after.aircraft["A"].occupied, before.occupied);
    assert_eq!(after.aircraft["A"].reserved, before.occupied);
    assert_eq!(after.sections["junction"].reserved_by, None);
    assert!(t.advance("A", 150.0).is_err());
    t.reserve_to("A", 150.0).unwrap();
    t.advance("A", 150.0).unwrap();
    assert_eq!(t.snapshot().sections["b"].occupied_by.as_deref(), Some("A"));
}

#[test]
fn reroute_cannot_teleport_resize_occupied_intervals_or_use_narrow_sections() {
    let mut t = tracker();
    add(&mut t, "A", &["a", "junction", "exit-a"]);
    t.reserve_to("A", 150.0).unwrap();
    t.advance("A", 90.0).unwrap(); // nose already occupies junction
    let before = t.clone();
    assert!(t.reroute("A", route(&["a", "b", "exit-a"])).is_err());
    assert_eq!(t, before);
    assert!(t.reroute("A", route(&["b", "junction", "exit-a"])).is_err());
    assert_eq!(t, before);
    let mut resized = route(&["a", "junction", "exit-a"]);
    resized[0].length_m = 99.0;
    assert!(t.reroute("A", resized).is_err());
    assert_eq!(t, before);
    assert!(t
        .reroute("A", route(&["a", "junction", "missing"]))
        .is_err());
    assert_eq!(t, before);
    let mut narrow = Tracker::new(vec![
        Section {
            id: "a".into(),
            clearance_width_m: 60.0,
        },
        Section {
            id: "narrow".into(),
            clearance_width_m: 35.0,
        },
    ])
    .unwrap();
    add(&mut narrow, "A", &["a"]);
    let before = narrow.clone();
    assert!(narrow.reroute("A", route(&["a", "narrow"])).is_err());
    assert_eq!(narrow, before);
}
