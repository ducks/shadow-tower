//! Typed, flight-scoped movement clearances. Radio wording never grants permission.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Pushback,
    Taxi,
    Land,
    TaxiIn,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Decision {
    #[serde(default)]
    pub radio: crate::airport_package::Radio,
    pub version: u8,
    pub flight_plan_id: String,
    pub flight_plan_revision: u32,
    pub id: String,
    pub flight_id: String,
    pub pilot_id: String,
    pub route_id: String,
    pub action: Action,
    pub requested_tick: u64,
    pub controller: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub pushback_at: Option<u64>,
    pub taxi_at: Option<u64>,
}
impl State {
    pub fn needed(self, tick: u64, pushback_ticks: u64) -> Option<Action> {
        match (self.pushback_at, self.taxi_at) {
            (None, _) => Some(Action::Pushback),
            (Some(start), None) if tick >= start && tick - start >= pushback_ticks => {
                Some(Action::Taxi)
            }
            _ => None,
        }
    }
    pub fn accept(self, action: Action, tick: u64, pushback_ticks: u64) -> anyhow::Result<Self> {
        anyhow::ensure!(
            self.needed(tick, pushback_ticks) == Some(action),
            "ground phase changed or clearance already accepted"
        );
        let mut next = self;
        match action {
            Action::Pushback => next.pushback_at = Some(tick),
            Action::Taxi => next.taxi_at = Some(tick),
            Action::Land | Action::TaxiIn => anyhow::bail!("landing is not a ground permission"),
        }
        Ok(next)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub decision_id: String,
    pub flight_id: String,
    pub route_id: String,
    pub callsign: String,
    pub action: Action,
    pub choice: Choice,
    pub reason: String,
}
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Approve,
    Hold,
    Readback,
    Unable,
}
impl Reply {
    pub fn validate(&self, d: &Decision, callsign: &str, pilot: bool) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.decision_id == d.id
                && self.flight_id == d.flight_id
                && self.route_id == d.route_id
                && self.action == d.action
                && self.callsign == callsign,
            "clearance reply does not match decision, flight, route, action or callsign"
        );
        anyhow::ensure!(
            self.reason.len() <= 300 && !self.reason.chars().any(char::is_control),
            "invalid ground decision reason"
        );
        anyhow::ensure!(
            if pilot {
                matches!(self.choice, Choice::Readback | Choice::Unable)
            } else {
                matches!(self.choice, Choice::Approve | Choice::Hold)
            },
            "clearance reply has wrong role"
        );
        Ok(())
    }
}
impl Decision {
    pub fn hold(&self, callsign: &str) -> String {
        if self.action == Action::Land {
            format!("{callsign}, landing clearance not issued. Simulation held at return entry.")
        } else {
            format!("{callsign}, hold position, standby.")
        }
    }
    pub fn unable(&self, callsign: &str) -> String {
        if self.action == Action::Land {
            format!("Unable to accept landing clearance, {callsign}.")
        } else {
            format!("Unable, holding position, {callsign}.")
        }
    }
    pub fn request(&self, callsign: &str) -> String {
        let r = &self.radio;
        match self.action {
            Action::TaxiIn => format!("{} ground, {callsign}, rollout complete on runway {}, request {} exit and taxi to {}.",r.facility,r.runway,r.exit,r.stand),
            Action::Land => format!("{} tower, {callsign}, returning for runway {}, request landing.",r.facility,r.runway),
            Action::Pushback => format!("{} ground, {callsign}, at {}, request pushback.",r.facility,r.stand),
            Action::Taxi => format!("{} ground, {callsign}, pushback complete, ready to taxi for runway {}.",r.facility,r.runway),
        }
    }
    pub fn instruction(&self, callsign: &str) -> String {
        let r = &self.radio;
        match self.action {
            Action::TaxiIn => format!("{callsign}, exit runway {} via {}, then {} to {}. No runway crossings.",r.runway,r.exit,r.arrival_route,r.stand),
            Action::Land => format!("{callsign}, continue the assigned simulated approach, runway {}, cleared to land.",r.runway),
            Action::Pushback => format!("{callsign}, pushback approved on the assigned {} route. Stop for tug disconnect and request taxi.",r.stand),
            Action::Taxi => format!("{callsign}, taxi via the {}. Hold short of runway {} at {}.",r.departure_route,r.runway,r.hold_point),
        }
    }
    pub fn readback(&self, callsign: &str) -> String {
        let r = &self.radio;
        match self.action {
            Action::TaxiIn => format!("Exit {} via {}, {} to {}, no runway crossings, {callsign}.",r.runway,r.exit,r.arrival_route,r.stand),
            Action::Land => format!("Assigned simulated approach, runway {}, cleared to land, {callsign}.",r.runway),
            Action::Pushback => format!("Pushback approved on the assigned {} route, will stop and request taxi, {callsign}.",r.stand),
            Action::Taxi => format!("{}, hold short runway {} at {}, {callsign}.",r.departure_route,r.runway,r.hold_point),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staged_permissions_reject_early_and_duplicate_actions() {
        let s = State::default();
        assert!(s.accept(Action::Taxi, 10, 20).is_err());
        let s = s.accept(Action::Pushback, 10, 20).unwrap();
        assert!(s.accept(Action::Pushback, 11, 20).is_err());
        assert!(s.accept(Action::Taxi, 29, 20).is_err());
        let s = s.accept(Action::Taxi, 30, 20).unwrap();
        assert_eq!(s.needed(1000, 20), None);
        assert!(s.accept(Action::Taxi, 31, 20).is_err());
    }
    #[test]
    fn readback_must_match_flight_route_and_decision() {
        let d = Decision {
            radio: Default::default(),
            version: 1,
            flight_plan_id: "plan".into(),
            flight_plan_revision: 1,
            id: "d".into(),
            flight_id: "f".into(),
            pilot_id: "p".into(),
            route_id: "r".into(),
            action: Action::Taxi,
            requested_tick: 0,
            controller: "model".into(),
        };
        let mut r = Reply {
            decision_id: "d".into(),
            flight_id: "f".into(),
            route_id: "r".into(),
            callsign: "C1".into(),
            action: Action::Taxi,
            choice: Choice::Readback,
            reason: "Matches assignment".into(),
        };
        assert!(r.validate(&d, "C1", true).is_ok());
        r.route_id = "wrong".into();
        assert!(r.validate(&d, "C1", true).is_err());
        r.route_id = "r".into();
        r.decision_id = "old".into();
        assert!(r.validate(&d, "C1", true).is_err());
        r.decision_id = "d".into();
        assert!(r.validate(&d, "C1", false).is_err());
    }
}
