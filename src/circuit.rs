//! Extend a completed departure along its configured fictional route.
//! The caller persists the returned phase before committing the start tick.
pub fn extend(
    mut frame: crate::departure::Frame,
    started: Option<u64>,
    tick: u64,
    seconds_per_tick: u64,
    route: &shadow_tower::air_route::AirRouteSpec,
) -> anyhow::Result<(crate::departure::Frame, Option<u64>)> {
    let Some(started) = started else {
        let next = (frame.phase == "departure complete").then_some(tick);
        return Ok((frame, next));
    };
    let elapsed = tick
        .checked_sub(started)
        .and_then(|t| t.checked_mul(seconds_per_tick))
        .ok_or_else(|| anyhow::anyhow!("invalid circuit time"))?;
    let sample = route.sample(elapsed as f64)?;
    frame.observation.latitude = sample.latitude_deg;
    frame.observation.longitude = sample.longitude_deg;
    frame.observation.altitude_m = Some(sample.altitude_m_msl);
    frame.observation.heading_deg = Some(sample.heading_true_deg);
    frame.observation.velocity_ms = Some(sample.speed_mps);
    frame.observation.vertical_rate_ms = Some(sample.vertical_rate_mps);
    frame.observation.on_ground = Some(false);
    frame.observation.observed_at = tick;
    frame.runway_occupied = false;
    frame.phase = if sample.complete {
        "return entry reached"
    } else {
        "flying circuit"
    };
    Ok((frame, Some(started)))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn circuit_requires_departure_completion_and_ends_before_landing() {
        let airport: crate::domain::Airport =
            toml::from_str(include_str!("../config/kpdx.toml")).unwrap();
        let route =
            serde_json::from_str(include_str!("../config/kpdx-local-circuit.json")).unwrap();
        let parked = crate::departure::frame(&airport.runways[0], 0);
        let (held, start) = extend(parked.clone(), None, 20, 1, &route).unwrap();
        assert_eq!(held, parked);
        assert_eq!(start, None);
        let end = crate::departure::frame(&airport.runways[0], 150);
        let (handoff, start) = extend(end.clone(), None, 150, 1, &route).unwrap();
        assert_eq!(handoff, end);
        assert_eq!(start, Some(150));
        let (flying, _) = extend(end.clone(), start, 151, 1, &route).unwrap();
        assert_eq!(flying.phase, "flying circuit");
        assert!(!flying.runway_occupied);
        let (arrived, _) = extend(end, start, 10000, 1, &route).unwrap();
        assert_eq!(arrived.phase, "return entry reached");
        assert_eq!(arrived.observation.on_ground, Some(false));
        assert!(!arrived.runway_occupied);
    }
}
