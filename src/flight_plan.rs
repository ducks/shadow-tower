//! Flight intent, separate from movement permissions and observed progress.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlightPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival_taxi: Option<crate::arrival_taxi::Plan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landing_plan: Option<crate::landing::Plan>,
    #[serde(default)]
    pub circuit_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub airborne_route: Option<shadow_tower::air_route::AirRouteSpec>,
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
            arrival_taxi: None,
            landing_plan: None,
            circuit_enabled: timing.circuit_enabled,
            airborne_route: None,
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

/// First observed phase ticks, projected from committed departure_phase events.
/// These measure simulation progress, not clearance issuance or wall-clock time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub pushback_started_tick: Option<u64>,
    pub taxi_started_tick: Option<u64>,
    pub takeoff_roll_started_tick: Option<u64>,
    pub initial_climb_tick: Option<u64>,
    pub completed_tick: Option<u64>,
    #[serde(default)]
    pub circuit_started_tick: Option<u64>,
    #[serde(default)]
    pub return_entry_tick: Option<u64>,
    #[serde(default)]
    pub approach_started_tick: Option<u64>,
    #[serde(default)]
    pub touchdown_tick: Option<u64>,
    #[serde(default)]
    pub landing_complete_tick: Option<u64>,
    #[serde(default)]
    pub runway_vacated_tick: Option<u64>,
    #[serde(default)]
    pub parked_tick: Option<u64>,
}
impl Progress {
    pub fn observe(&mut self, tick: u64, phase: &str) {
        let target = match phase {
            "pushing back" => &mut self.pushback_started_tick,
            "taxiing" => &mut self.taxi_started_tick,
            "takeoff roll" => &mut self.takeoff_roll_started_tick,
            "initial climb" => &mut self.initial_climb_tick,
            "departure complete" => &mut self.completed_tick,
            "flying circuit" => &mut self.circuit_started_tick,
            "return entry reached" | "awaiting landing clearance" => &mut self.return_entry_tick,
            "final approach" => &mut self.approach_started_tick,
            "touchdown" => &mut self.touchdown_tick,
            "landing complete" | "awaiting arrival taxi" => &mut self.landing_complete_tick,
            "taxiing to stand" => &mut self.runway_vacated_tick,
            "parked" => &mut self.parked_tick,
            _ => return,
        };
        target.get_or_insert(tick);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_records_first_observation_not_permission_or_waiting() {
        let mut progress = Progress::default();
        for phase in [
            "scheduled",
            "awaiting pushback",
            "at gate",
            "awaiting taxi",
            "holding short",
            "lining up",
        ] {
            progress.observe(10, phase);
        }
        assert_eq!(progress, Progress::default());
        progress.observe(12, "pushing back");
        progress.observe(13, "pushing back");
        assert_eq!(progress.pushback_started_tick, Some(12));
        assert_eq!(progress.taxi_started_tick, None);
        progress.observe(30, "taxiing");
        progress.observe(90, "takeoff roll");
        progress.observe(110, "initial climb");
        progress.observe(200, "departure complete");
        assert_eq!(progress.taxi_started_tick, Some(30));
        assert_eq!(progress.takeoff_roll_started_tick, Some(90));
        assert_eq!(progress.initial_climb_tick, Some(110));
        assert_eq!(progress.completed_tick, Some(200));
    }
}
