use shadow_tower::{ground::Position, procedure_flight::Trajectory, procedures::Context};
fn setup() -> (Context, Position) {
    let mut context = Context::load(std::path::Path::new(
        "config/procedures/kpdx-departure-intent.json",
    ))
    .unwrap();
    for route in context.flight_routes.values_mut() {
        route.departure_profile.as_mut().unwrap().max_bank_deg = None;
    }
    (
        context,
        Position {
            latitude_deg: 45.583428,
            longitude_deg: -122.566444,
        },
    )
}
#[test]
fn intercept_then_course_to_fix_and_three_nm_handoff() {
    let (c, start) = setup();
    let intent = &c.flight_routes["FLIGHT_A"];
    let branch = c.catalog.branch(&intent.departure).unwrap();
    let profile = intent.departure_profile.as_ref().unwrap();
    let route = Trajectory::compile(branch, start, 210., profile).unwrap();
    assert_eq!(route.segments.len(), 5);
    let first = route.sample(0.).unwrap();
    assert_eq!(first.position, start);
    assert!((first.heading_true_deg - 117.6).abs() < 1e-8);
    let last = route.sample(route.duration_seconds()).unwrap();
    let north = (last.position.latitude_deg - start.latitude_deg) * 111195.08;
    let east = (last.position.longitude_deg - start.longitude_deg)
        * 111195.08
        * start.latitude_deg.to_radians().cos();
    assert!((north.hypot(east) - 3. * 1852.).abs() < 1e-6);
    assert!(last.edge_id.ends_with("/020")); // Handoff during CF; never claim entire SID complete.
    assert!((last.heading_true_deg - 96.8).abs() < 1e-8);
    assert!(last.complete && last.edge_fraction > 0. && last.edge_fraction < 1.);
    assert_eq!(route.sample(10000.).unwrap().position, last.position);
    assert!(route.sample(-1.).is_err());
    // Every subsequent target remains the actual published fix.
    for (segment, leg) in route.segments[1..].iter().zip(&branch.legs[1..]) {
        let fix = leg.fix.as_ref().unwrap();
        assert_eq!(segment.to.latitude_deg, fix.latitude_deg);
        assert_eq!(segment.to.longitude_deg, fix.longitude_deg);
    }
    for t in 0..route.duration_seconds().ceil() as u64 {
        let a = route.sample(t as f64).unwrap();
        let b = route.sample(t as f64 + 1.).unwrap();
        let distance = ((a.position.latitude_deg - b.position.latitude_deg) * 111195.08).hypot(
            (a.position.longitude_deg - b.position.longitude_deg)
                * 111195.08
                * start.latitude_deg.to_radians().cos(),
        );
        assert!(distance <= profile.speed_mps + 1e-6);
        assert!(
            b.altitude_m_msl >= a.altitude_m_msl
                && b.altitude_m_msl <= profile.assigned_altitude_m_msl
        );
    }
}
#[test]
fn unsupported_or_impossible_routes_fail_without_shortcuts() {
    let (c, start) = setup();
    let intent = &c.flight_routes["FLIGHT_A"];
    let profile = intent.departure_profile.as_ref().unwrap();
    let original = c.catalog.branch(&intent.departure).unwrap();
    let mut b = original.clone();
    b.legs[0].magnetic_course = b.legs[1].magnetic_course.clone();
    assert!(Trajectory::compile(&b, start, 210., profile).is_err());
    let mut b = original.clone();
    b.legs[2].path_terminator = "VM".into();
    assert!(Trajectory::compile(&b, start, 210., profile).is_err());
    let mut b = original.clone();
    b.legs[2].altitude_1 = "04000".into();
    assert!(Trajectory::compile(&b, start, 210., profile).is_err());
    let mut p = profile.clone();
    p.handoff_distance_nm = 100.;
    assert!(Trajectory::compile(original, start, 210., &p).is_err());
    let mut p = profile.clone();
    p.speed_mps = f64::NAN;
    assert!(Trajectory::compile(original, start, 210., &p).is_err());
}

#[test]
fn extending_control_area_follows_published_track_to_fix_legs() {
    let (context, start) = setup();
    let intent = &context.flight_routes["FLIGHT_A"];
    let mut profile = intent.departure_profile.clone().unwrap();
    profile.handoff_distance_nm = 30.;
    let branch = context.catalog.branch(&intent.departure).unwrap();
    let route = Trajectory::compile(branch, start, 210., &profile).unwrap();
    let mut seconds = 0.;
    for segment in &route.segments[..4] {
        let north = (segment.to.latitude_deg - segment.from.latitude_deg) * 111195.08;
        let east = (segment.to.longitude_deg - segment.from.longitude_deg)
            * 111195.08
            * start.latitude_deg.to_radians().cos();
        seconds += north.hypot(east) / profile.speed_mps;
        let sample = route.sample(seconds).unwrap();
        assert!((sample.position.latitude_deg - segment.to.latitude_deg).abs() < 1e-9);
        assert!((sample.position.longitude_deg - segment.to.longitude_deg).abs() < 1e-9);
    }
    assert!(route
        .sample(route.duration_seconds())
        .unwrap()
        .edge_id
        .ends_with("/050"));
}

#[test]
fn bank_limited_intercept_has_continuous_heading_and_real_transition_state() {
    let (c, start) = setup();
    let intent = &c.flight_routes["FLIGHT_A"];
    let mut profile = intent.departure_profile.clone().unwrap();
    profile.max_bank_deg = Some(25.);
    let route = Trajectory::compile(
        c.catalog.branch(&intent.departure).unwrap(),
        start,
        210.,
        &profile,
    )
    .unwrap();
    let max_rate = (9.80665 * 25_f64.to_radians().tan() / profile.speed_mps).to_degrees();
    let mut turns = 0;
    let dt = 0.02;
    for i in 0..(route.duration_seconds() / dt).floor() as usize {
        let a = route.sample(i as f64 * dt).unwrap();
        let b = route.sample((i + 1) as f64 * dt).unwrap();
        let heading_delta =
            (b.heading_true_deg - a.heading_true_deg + 180.).rem_euclid(360.) - 180.;
        assert!(heading_delta.abs() / dt <= max_rate + 1e-6);
        let north = (b.position.latitude_deg - a.position.latitude_deg) * 111195.08;
        let east = (b.position.longitude_deg - a.position.longitude_deg)
            * 111195.08
            * start.latitude_deg.to_radians().cos();
        assert!((north.hypot(east) / dt - profile.speed_mps).abs() < 0.01);
        let heading = east.atan2(north).to_degrees().rem_euclid(360.);
        let tangent_error = (heading - a.heading_true_deg + 180.).rem_euclid(360.) - 180.;
        assert!(tangent_error.abs() < 0.1, "nose and velocity disagree");
        if a.bank_deg.abs() > 0. {
            turns += 1;
            assert_eq!(a.bank_deg, -25.);
            assert!(a.edge_id.ends_with("/010"));
            assert!(a.transitioning_to.as_ref().unwrap().ends_with("/020"));
        }
    }
    assert!(turns > 100);
    let end = route.sample(route.duration_seconds()).unwrap();
    assert!(end.transitioning_to.is_none() && end.bank_deg == 0.);
    assert!((end.heading_true_deg - 96.8).abs() < 1e-8);
    let radius = ((end.position.latitude_deg - start.latitude_deg) * 111195.08).hypot(
        (end.position.longitude_deg - start.longitude_deg)
            * 111195.08
            * start.latitude_deg.to_radians().cos(),
    );
    assert!((radius - 5556.).abs() < 1e-6);
    assert!(route.local_path().len() > 100);
}

#[test]
fn bank_profile_rejects_unhandled_passage_flags_and_preserves_legacy_serialization() {
    let (c, start) = setup();
    let intent = &c.flight_routes["FLIGHT_A"];
    let mut profile = intent.departure_profile.clone().unwrap();
    assert!(!serde_json::to_string(&profile)
        .unwrap()
        .contains("max_bank_deg"));
    profile.max_bank_deg = Some(25.);
    let mut branch = c.catalog.branch(&intent.departure).unwrap().clone();
    branch.legs[1].waypoint_description = "EY  ".into();
    assert!(Trajectory::compile(&branch, start, 210., &profile).is_err());
    profile.max_bank_deg = Some(90.);
    assert!(profile.validate().is_err());
}

#[test]
fn control_boundary_can_end_inside_an_intercept_turn() {
    let (c, start) = setup();
    let intent = &c.flight_routes["FLIGHT_A"];
    let mut profile = intent.departure_profile.clone().unwrap();
    profile.max_bank_deg = Some(25.);
    profile.handoff_distance_nm = 1.2;
    let route = Trajectory::compile(
        c.catalog.branch(&intent.departure).unwrap(),
        start,
        210.,
        &profile,
    )
    .unwrap();
    let sample = route.sample(route.duration_seconds()).unwrap();
    assert!(sample.complete && sample.bank_deg != 0. && sample.transitioning_to.is_some());
    let radius = ((sample.position.latitude_deg - start.latitude_deg) * 111195.08).hypot(
        (sample.position.longitude_deg - start.longitude_deg)
            * 111195.08
            * start.latitude_deg.to_radians().cos(),
    );
    assert!((radius - 1.2 * 1852.).abs() < 1e-6);
}
