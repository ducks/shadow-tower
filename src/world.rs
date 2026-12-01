//! Shared state for the departure scenario. Other simulation modes retain their own engines.
use crate::{
    departure,
    domain::{Airport, CockpitTransmission, Transmission},
};
use serde::Serialize;
#[derive(Clone, Debug, Serialize)]
pub struct PilotIdentity {
    pub id: String,
    pub flight_id: String,
}
#[derive(Clone)]
pub struct ActiveFlight {
    pub id: String,
    pub plan_index: usize,
    pub started: u64,
    pub arrival: crate::simulation::Arrival,
}
pub struct World {
    pub airport: Airport,
    pub active_flights: Vec<ActiveFlight>,
    pub tracker: crate::traffic::Tracker,
    pub schedule: crate::schedule::Board,
    pub departure_id: Option<String>,
    pub departure_frame: Option<departure::Frame>,
    pub circuit_started_tick: Option<u64>,
    pub landing_cleared_at: Option<u64>,
    pub arrival_taxi_cleared_at: Option<u64>,
    pub departure_progress: crate::flight_plan::Progress,
    pub ground_control: crate::clearance::State,
    pub departure_state: crate::kernel::DepartureState,
    pub pilot: Option<PilotIdentity>,
    pub flight_plan: Option<crate::flight_plan::FlightPlan>,
    // Per-flight radio history. Cockpit conversations will use a separate channel.
    pub pilot_conversation: Vec<Transmission>,
    pub cockpit_conversation: Vec<CockpitTransmission>,
}
pub struct WorldInit {
    pub airport: Airport,
    pub departure_id: Option<String>,
    pub pilot: Option<PilotIdentity>,
    pub flight_plan: Option<crate::flight_plan::FlightPlan>,
    pub tracker: crate::traffic::Tracker,
    pub schedule: crate::schedule::Board,
    pub active_flights: Vec<ActiveFlight>,
    pub departure_state: crate::kernel::DepartureState,
}
impl World {
    pub fn new(init: WorldInit) -> Self {
        let WorldInit {
            airport,
            departure_id,
            pilot,
            flight_plan,
            tracker,
            schedule,
            active_flights,
            departure_state,
        } = init;
        Self {
            airport,
            active_flights,
            tracker,
            schedule,
            departure_id,
            departure_frame: None,
            departure_progress: Default::default(),
            circuit_started_tick: None,
            landing_cleared_at: None,
            arrival_taxi_cleared_at: None,
            departure_state,
            ground_control: crate::clearance::State::default(),
            pilot,
            flight_plan,
            pilot_conversation: vec![],
            cockpit_conversation: vec![],
        }
    }
}
