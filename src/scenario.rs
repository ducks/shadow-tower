//! Legacy bundled arrival-demo fixtures and scenario selection.
//! The configurable departure engine obtains its identity from an airport package.
use crate::schedule::{Board, Flight};

/// Session choice; all choices use the common session-start path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    Original,
    ScriptedDeparture,
    OpenapDeparture,
}
impl Selection {
    pub fn from_command(command: &str) -> Option<Self> {
        match command {
            "scenario-original" => Some(Self::Original),
            "scenario-scripted" => Some(Self::ScriptedDeparture),
            "scenario-openap" => Some(Self::OpenapDeparture),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlannedArrival {
    pub callsign: &'static str,
    pub origin: &'static str,
    pub scheduled_local: &'static str,
}
// About 21 reporting-carrier arrivals per hour were scheduled in the 09:00 local
// hour. Three-minute spacing approximates that rate, but these are invented flights.
pub const ARRIVALS: [PlannedArrival; 4] = [
    PlannedArrival {
        callsign: "CASCADE21",
        origin: "SEA",
        scheduled_local: "09:10",
    },
    PlannedArrival {
        callsign: "COLUMBIA42",
        origin: "DEN",
        scheduled_local: "09:13",
    },
    PlannedArrival {
        callsign: "TIMBER73",
        origin: "LAX",
        scheduled_local: "09:16",
    },
    PlannedArrival {
        callsign: "CASCADE84",
        origin: "SFO",
        scheduled_local: "09:19",
    },
];
pub const SPAWN_INTERVAL_SECONDS: u64 = 180;
pub const WINDOW_SECONDS: u64 = 360;

pub fn board(started: usize, active: &[usize]) -> Board {
    Board {
        flights: ARRIVALS.iter().enumerate().map(|(i, f)| Flight {
            number: f.callsign.into(), callsign: Some(f.callsign.into()),
            direction: "arrival".into(), other_airport: Some(f.origin.into()),
            scheduled_local: Some(format!("{} simulated local", f.scheduled_local)),
            status: Some(if active.contains(&i) { "in simulation" } else if i < started { "observation window ended" } else { "planned" }.into()),
        }).collect(),
        updated_at: Some(0),
        status: "Simulated plans · inspired by PDX October 2025 BTS hourly patterns · not actual flights".into(),
    }
}
pub fn departure_board(
    phase: &str,
    release_tick: u64,
    settings: &crate::airport_package::Manifest,
) -> Board {
    Board {
        flights: vec![Flight {
            number: settings.callsign.clone(),
            callsign: Some(settings.callsign.clone()),
            direction: "departure".into(),
            other_airport: Some(format!("{} circuit", settings.radio.airport)),
            scheduled_local: Some(format!("T + {release_tick} ticks")),
            status: Some(phase.into()),
        }],
        updated_at: Some(0),
        status: "Fictional scheduled departure · AI-cleared departure · simulated path · return not simulated yet".into(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plans_are_reproducible_and_show_lifecycle_honestly() {
        let first = board(1, &[0]);
        let second = board(2, &[1]);
        assert_eq!(first.flights.len(), 4);
        assert_eq!(first.flights[0].status.as_deref(), Some("in simulation"));
        assert_eq!(
            second.flights[0].status.as_deref(),
            Some("observation window ended")
        );
        assert_eq!(second.flights[1].status.as_deref(), Some("in simulation"));
        assert_eq!(first.flights[0].number, second.flights[0].number);
    }
}
