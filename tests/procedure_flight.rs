use shadow_tower::{ground::Position, procedure_flight::Trajectory, procedures::Context};
fn setup() -> (Context, Position) {
    (
        Context::load(std::path::Path::new(
            "config/procedures/kpdx-departure-intent.json",
        ))
        .unwrap(),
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
