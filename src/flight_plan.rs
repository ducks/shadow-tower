//! Flight intent, separate from movement permissions and observed progress.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlightPlan {
    pub id: String,
    pub revision: u32,
    pub flight_id: String,
    pub callsign: String,
    pub departure_airport: String,
    pub destination_airport: String,
    pub departure_stand: Option<String>,
    pub planned_departure_runway: String,
    pub ground_route_id: Option<String>,
    pub intent: String,
    pub scheduled_release_tick: u64,
    pub seconds_per_tick: u64,
    pub source: String,
    pub execution_scope: String,
}
impl FlightPlan {
    pub fn departure(
        flight_id: &str,
        callsign: &str,
        timing: &crate::store::DepartureTiming,
    ) -> Self {
        let route = timing.ground_route.as_ref();
        let ground_route_id = route
            .and_then(|r| {
                r.get("route_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| r.as_str())
            })
            .map(str::to_owned);
        let c12 = ground_route_id.as_deref() == Some("kpdx-c12-k1-departure-v1");
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            revision: 1,
            flight_id: flight_id.into(),
            callsign: callsign.into(),
            departure_airport: "KPDX".into(),
            destination_airport: "KPDX".into(),
            departure_stand: c12.then(|| "C12".into()),
            planned_departure_runway: "10L".into(),
            ground_route_id,
            intent: "local circuit and return".into(),
            scheduled_release_tick: timing.release_tick,
            seconds_per_tick: timing.seconds_per_tick,
            source: "fictional departure scenario".into(),
            execution_scope: "Departure only; circuit, return, landing and arrival taxi are not implemented. No published airborne route or waypoints assigned.".into(),
        }
    }
}
