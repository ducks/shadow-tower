//! Flight intent, separate from movement permissions and observed progress.
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct DepartureTiming {
    pub package: crate::airport_package::Package,
    pub arrival_taxi_enabled: bool,
    pub landing_enabled: bool,
    pub circuit_enabled: bool,
    pub seconds_per_tick: u64,
    pub release_tick: u64,
    pub ready_tick: u64,
    pub ground_route: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlightPlan {
    #[serde(default)]
    pub radio: crate::airport_package::Radio,
    #[serde(default)]
    pub scenario_id: String,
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
    pub fn build(
        id: &str,
        callsign: &str,
        trajectory: &crate::departure::TrajectorySource,
        timing: &DepartureTiming,
    ) -> anyhow::Result<Self> {
        let mut plan = Self::departure(id, callsign, timing);
        if timing
            .ground_route
            .as_ref()
            .and_then(|r| r["route_id"].as_str())
            == timing.package.departure_taxi["route_id"].as_str()
            && matches!(trajectory, crate::departure::TrajectorySource::Scripted)
        {
            plan.airborne_route = Some(timing.package.circuit.clone());
            plan.execution_scope = "Departure with a configured circuit proposal.".into();
        }
        anyhow::ensure!(
            !plan.circuit_enabled || plan.airborne_route.is_some(),
            "circuit execution requires the configured scripted departure route"
        );
        if plan.circuit_enabled {
            plan.execution_scope = "Departure and configured circuit to return entry; separate approach permission required.".into();
        }
        if timing.landing_enabled {
            anyhow::ensure!(plan.circuit_enabled, "landing requires circuit execution");
            plan.landing_plan = Some(crate::landing::Plan::for_route(
                plan.airborne_route.as_ref().expect("validated circuit"),
                &timing.package.runway,
                &timing.package.manifest,
            )?);
            plan.execution_scope = "Departure, circuit and separately cleared landing; stops on the runway after rollout.".into();
        }
        if timing.arrival_taxi_enabled {
            let landing = plan
                .landing_plan
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("arrival taxi requires landing execution"))?;
            let arrival = timing.package.arrival_taxi.clone();
            let start = arrival.exit.waypoints[0];
            landing.stop = crate::landing::Point {
                latitude_deg: start.latitude_deg,
                longitude_deg: start.longitude_deg,
                altitude_m_msl: arrival.elevation_m,
            };
            landing.id.push_str("-exit");
            landing.source = "Scenario landing with rollout stop joined to the configured runway-exit route; no aircraft performance validation.".into();
            plan.arrival_taxi = Some(arrival);
            plan.execution_scope = "Departure, circuit, separately cleared landing and exit/taxi to the configured stand. Runway remains occupied until the exit release marker.".into();
        }
        Ok(plan)
    }

    fn departure(flight_id: &str, callsign: &str, timing: &DepartureTiming) -> Self {
        let route = timing.ground_route.as_ref();
        let ground_route_id = route
            .and_then(|r| {
                r.get("route_id")
                    .and_then(|v| v.as_str())
                    .or_else(|| r.as_str())
            })
            .map(str::to_owned);
        let configured =
            ground_route_id.as_deref() == timing.package.departure_taxi["route_id"].as_str();
        let settings = &timing.package.manifest;
        Self {
            radio: settings.radio.clone(),
            scenario_id: settings.id.clone(),
            arrival_taxi: None,
            landing_plan: None,
            circuit_enabled: timing.circuit_enabled,
            airborne_route: None,
            id: uuid::Uuid::new_v4().to_string(),
            revision: 1,
            flight_id: flight_id.into(),
            callsign: callsign.into(),
            departure_airport: settings.radio.airport.clone(),
            destination_airport: settings.radio.airport.clone(),
            departure_stand: configured.then(|| settings.radio.stand.clone()),
            planned_departure_runway: settings.radio.runway.clone(),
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
