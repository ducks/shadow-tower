//! Headless airport resource coordination with explicit, illustrative stage durations.
//! Version 1 models coarse ownership; version 2 adds adapter-supplied ground sections.
//! Neither models airborne separation or real aircraft dynamics.
use serde::{Deserialize, Serialize};
use shadow_sim_core::{Model, Record, ResourceError, Resources, Simulation, Tick};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Durations {
    pub pushback: Tick,
    pub taxi_out: Tick,
    pub takeoff: Tick,
    pub circuit: Tick,
    pub landing: Tick,
    pub runway_exit: Tick,
    pub taxi_in: Tick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlightKind {
    #[default]
    Return,
    Departure,
    Arrival,
}
impl FlightKind {
    fn is_return(&self) -> bool {
        *self == Self::Return
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlightPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival_profile: Option<crate::arrival_flight::Profile>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub spawn_on_release: bool,
    #[serde(default, skip_serializing_if = "FlightKind::is_return")]
    pub kind: FlightKind,
    pub id: String,
    pub origin_stand: String,
    pub destination_stand: String,
    pub release_tick: Tick,
    pub durations: Durations,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedures: Option<crate::procedures::Context>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<crate::operations_surface::Plan>,
    pub version: u8,
    pub runway: String,
    pub stands: Vec<String>,
    pub flights: Vec<FlightPlan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Scheduled,
    Inbound,
    Holding,
    ApproachCleared,
    AtStand,
    PushingBack,
    AwaitingTaxi,
    TaxiingOut,
    HoldingShort,
    TakingOff,
    Circuit,
    Departing,
    Departed,
    AwaitingLanding,
    Landing,
    AwaitingTaxiIn,
    ExitingRunway,
    TaxiingIn,
    Parked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Hold,
    Pushback,
    TaxiOut,
    Takeoff,
    Land,
    TaxiIn,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Flight {
    #[serde(skip_serializing_if = "Option::is_none")]
    taxi_motion: Option<crate::operations_surface::TaxiMotion>,
    plan: FlightPlan,
    phase: Phase,
    phase_started_tick: Tick,
    due_tick: Option<Tick>,
    #[serde(skip_serializing_if = "Option::is_none")]
    holding_started_tick: Option<Tick>,
}
impl Flight {
    pub fn taxi_motion(&self) -> Option<&crate::operations_surface::TaxiMotion> {
        self.taxi_motion.as_ref()
    }
    pub fn plan(&self) -> &FlightPlan {
        &self.plan
    }
    pub fn phase_started_tick(&self) -> Tick {
        self.phase_started_tick
    }
    pub fn due_tick(&self) -> Option<Tick> {
        self.due_tick
    }
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn pending_permissions(&self, tick: Tick) -> Vec<Permission> {
        let mut permissions: Vec<_> = self.pending_permission(tick).into_iter().collect();
        if self.phase == Phase::Holding {
            permissions.push(Permission::Hold);
        }
        permissions
    }
    pub fn pending_permission(&self, tick: Tick) -> Option<Permission> {
        match self.phase {
            Phase::AtStand if tick >= self.plan.release_tick => Some(Permission::Pushback),
            Phase::AwaitingTaxi => Some(Permission::TaxiOut),
            Phase::HoldingShort => Some(Permission::Takeoff),
            Phase::AwaitingLanding | Phase::Holding => Some(Permission::Land),
            Phase::AwaitingTaxiIn => Some(Permission::TaxiIn),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct State {
    #[serde(skip)]
    graph: Arc<crate::operations_graph::Graph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    surface: Option<crate::operations_surface::Runtime>,
    runway: String,
    resources: Resources,
    flights: BTreeMap<String, Flight>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Rejection {
    InvalidScenario {
        reason: String,
    },
    UnknownFlight {
        flight_id: String,
    },
    NotReleased {
        release_tick: Tick,
    },
    WrongPhase {
        phase: Phase,
        permission: Permission,
    },
    ResourceBusy {
        resource: String,
        owner: String,
    },
    InvalidOwnership {
        resource: String,
    },
    AdvanceRequired {
        tick: Tick,
    },
    TimeOverflow,
}
impl From<ResourceError> for Rejection {
    fn from(value: ResourceError) -> Self {
        match value {
            ResourceError::Busy { resource, owner } => Self::ResourceBusy { resource, owner },
            ResourceError::Unknown(resource) | ResourceError::NotOwner(resource) => {
                Self::InvalidOwnership { resource }
            }
        }
    }
}

fn stand_key(stand: &str) -> String {
    format!("stand/{stand}")
}
impl State {
    /// A stopped cycle cannot release its own reservations on fixed routes.
    pub fn taxi_deadlock(&self) -> Option<crate::operations_surface::TaxiDeadlock> {
        self.surface.as_ref()?.deadlock(&self.flights)
    }

    /// Next movement deadline or unreleased flight, independent of controller policy.
    pub fn next_activity_tick(&self, tick: Tick) -> Option<Tick> {
        self.flights
            .values()
            .filter(|f| {
                matches!(f.phase, Phase::AtStand | Phase::Scheduled) && f.plan.release_tick > tick
            })
            .map(|f| f.plan.release_tick)
            .chain(self.next_due().map(|(due, _)| due))
            .chain(self.surface.as_ref().and_then(|_| {
                self.flights
                    .values()
                    .any(|f| {
                        matches!(
                            f.phase,
                            Phase::PushingBack
                                | Phase::TaxiingOut
                                | Phase::ExitingRunway
                                | Phase::TaxiingIn
                        )
                    })
                    .then(|| tick.checked_add(1))
                    .flatten()
            }))
            .min()
    }
    pub fn from_scenario(scenario: &Scenario) -> Result<Self, Rejection> {
        let invalid = |reason: &str| Rejection::InvalidScenario {
            reason: reason.into(),
        };
        let valid_id = |id: &str| {
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        if !matches!(
            (scenario.version, scenario.surface.is_some()),
            (1, false) | (2, true)
        ) || !valid_id(&scenario.runway)
            || scenario.stands.is_empty()
            || scenario.flights.is_empty()
        {
            return Err(invalid("expected version 1 without sections or version 2 with sections, a runway, stands and flights"));
        }
        if let Some(context) = &scenario.procedures {
            context
                .validate(&scenario.flights, &scenario.runway)
                .map_err(|e| invalid(&e.to_string()))?;
        }
        let stands: BTreeSet<_> = scenario.stands.iter().collect();
        if stands.len() != scenario.stands.len() || !stands.iter().all(|s| valid_id(s)) {
            return Err(invalid("stand IDs must be valid and unique"));
        }
        let runway = format!("runway/{}", scenario.runway);
        let mut resources = Resources::new(
            [runway.clone(), "surface".into()]
                .into_iter()
                .chain(scenario.stands.iter().map(|s| stand_key(s))),
        );
        let mut flights = BTreeMap::new();
        for plan in &scenario.flights {
            let d = &plan.durations;
            if !valid_id(&plan.id)
                || flights.contains_key(&plan.id)
                || !stands.contains(&plan.origin_stand)
                || !stands.contains(&plan.destination_stand)
                || [
                    d.pushback,
                    d.taxi_out,
                    d.takeoff,
                    d.circuit,
                    d.landing,
                    d.runway_exit,
                    d.taxi_in,
                ]
                .contains(&0)
            {
                return Err(invalid(
                    "invalid flight ID, stand reference, or zero movement duration",
                ));
            }
            if (plan.kind == FlightKind::Arrival) != plan.arrival_profile.is_some() {
                return Err(invalid("arrival lifecycle requires an arrival profile"));
            }
            if let Some(profile) = &plan.arrival_profile {
                profile.validate().map_err(|e| invalid(&e.to_string()))?;
                if !plan.spawn_on_release || d.circuit != profile.inbound_seconds {
                    return Err(invalid(
                        "arrival must spawn on release with matching inbound duration",
                    ));
                }
            }
            if !plan.spawn_on_release {
                resources.acquire(&stand_key(&plan.origin_stand), &plan.id)?;
            }
            flights.insert(
                plan.id.clone(),
                Flight {
                    taxi_motion: None,
                    plan: plan.clone(),
                    phase: if plan.spawn_on_release {
                        Phase::Scheduled
                    } else {
                        Phase::AtStand
                    },
                    phase_started_tick: 0,
                    due_tick: None,
                    holding_started_tick: None,
                },
            );
        }
        let surface = scenario
            .surface
            .as_ref()
            .map(|plan| crate::operations_surface::Runtime::new(plan, &flights))
            .transpose()?;
        let graph = Arc::new(crate::operations_graph::Graph::build(scenario));
        Ok(Self {
            graph,
            surface,
            runway,
            resources,
            flights,
        })
    }
    pub fn airport_graph(&self) -> &crate::operations_graph::Graph {
        &self.graph
    }

    /// Read-only explanation. A positive answer is not a reservation; the
    /// eventual clearance is always validated again against current state.
    pub fn assess_clearance(
        &self,
        tick: Tick,
        id: &str,
        permission: Permission,
    ) -> crate::operations_graph::Assessment {
        use crate::operations_graph::{
            movement_id, permission_name, Assessment, Blocker, MovementSummary,
        };
        let rejection = AirportModel::transition(
            self,
            tick,
            &Action::Clear {
                flight_id: id.into(),
                permission,
            },
        )
        .err();
        let movement = self.graph.movements.get(&movement_id(id, permission));
        let claims = self.surface_claims();
        let mut blockers = BTreeMap::<String, Blocker>::new();
        if rejection.is_none() || matches!(rejection, Some(Rejection::ResourceBusy { .. })) {
            if let Some(movement) = movement {
                let mut required = movement.requires.clone();
                if matches!(
                    permission,
                    Permission::TaxiOut | Permission::Land | Permission::TaxiIn
                ) {
                    if let Some(surface) = self.surface.as_ref().filter(|s| s.following()) {
                        required = surface
                            .clearance_sections(id, permission)
                            .into_iter()
                            .collect();
                        if permission == Permission::Land {
                            required.insert(self.runway.clone());
                            required.insert(stand_key(&self.flights[id].plan.destination_stand));
                        }
                    }
                }
                for resource in &required {
                    let owner = claims
                        .get(resource)
                        .and_then(|c| c.reserved_by.as_deref())
                        .or_else(|| self.resources.owner(resource).ok().flatten());
                    if let Some(owner) = owner.filter(|owner| *owner != id) {
                        let blocker = blockers.entry(owner.into()).or_insert_with(|| Blocker {
                            owner: owner.into(),
                            occupied_section_count: 0,
                            reserved_section_count: 0,
                            occupied_sections: vec![],
                            reserved_sections: vec![],
                            other_resources: vec![],
                        });
                        if let Some(claim) = claims.get(resource) {
                            if claim.occupied_by.is_some() {
                                blocker.occupied_sections.push(resource.clone());
                            } else {
                                blocker.reserved_sections.push(resource.clone());
                            }
                        } else {
                            blocker.other_resources.push(resource.clone());
                        }
                    }
                }
            }
        }
        for blocker in blockers.values_mut() {
            blocker.occupied_section_count = blocker.occupied_sections.len();
            blocker.reserved_section_count = blocker.reserved_sections.len();
            blocker.occupied_sections.truncate(6);
            blocker.reserved_sections.truncate(6);
        }
        let allowed = rejection.is_none();
        let explanation = if allowed {
            format!("{id}: {} is permitted by the current engine rules; route relationships describe potential future contention.",permission_name(permission))
        } else if !blockers.is_empty() {
            format!(
                "{id}: {} is blocked: {}.",
                permission_name(permission),
                blockers
                    .values()
                    .map(|b| format!(
                        "{} holds {} occupied ground sections, {} reserved ground sections and {}",
                        b.owner,
                        b.occupied_section_count,
                        b.reserved_section_count,
                        if b.other_resources.is_empty() {
                            "no other required resources".into()
                        } else {
                            b.other_resources.join(", ")
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        } else {
            format!(
                "{id}: {} is not permitted: {:?}.",
                permission_name(permission),
                rejection.as_ref().unwrap()
            )
        };
        let downstream = movement
            .and_then(|m| m.next_movement.as_ref())
            .and_then(|id| self.graph.movements.get(id));
        Assessment {
            tick,
            flight_id: id.into(),
            permission,
            allowed,
            rejection,
            movement: movement.map(MovementSummary::from),
            blockers: blockers.into_values().collect(),
            relationships: movement
                .and_then(|m| self.graph.relationships.get(&m.id))
                .cloned()
                .unwrap_or_default(),
            downstream: downstream.map(MovementSummary::from),
            downstream_relationships: downstream
                .and_then(|m| self.graph.relationships.get(&m.id))
                .cloned()
                .unwrap_or_default(),
            explanation,
        }
    }

    pub fn surface_traffic(&self) -> serde_json::Value {
        self.surface
            .as_ref()
            .map(|s| s.traffic_summary())
            .unwrap_or_else(|| serde_json::json!([]))
    }
    pub fn surface_claims(&self) -> BTreeMap<String, crate::surface::Claim> {
        self.surface
            .as_ref()
            .map(|s| s.claims())
            .unwrap_or_default()
    }
    pub fn flights(&self) -> &BTreeMap<String, Flight> {
        &self.flights
    }
    pub fn runway_owner(&self) -> Option<&str> {
        self.resources
            .owner(&self.runway)
            .expect("registered runway")
    }
    pub fn surface_owner(&self) -> Option<&str> {
        self.resources.owner("surface").expect("registered surface")
    }
    pub fn stand_owner(&self, stand: &str) -> Result<Option<&str>, ResourceError> {
        self.resources.owner(&stand_key(stand))
    }
    pub fn complete(&self) -> bool {
        self.flights
            .values()
            .all(|f| matches!(f.phase, Phase::Parked | Phase::Departed))
    }
    fn next_due(&self) -> Option<(Tick, String)> {
        self.flights
            .iter()
            .filter_map(|(id, f)| f.due_tick.map(|tick| (tick, id.clone())))
            .min()
    }
    fn resource(
        &mut self,
        tick: Tick,
        id: &str,
        resource: &str,
        acquire: bool,
        events: &mut Vec<Event>,
    ) -> Result<(), Rejection> {
        if resource == "surface" && self.surface.is_some() {
            return Ok(());
        }
        if acquire {
            self.resources.acquire(resource, id)?;
        } else {
            self.resources.release(resource, id)?;
        }
        events.push(Event {
            tick,
            flight_id: id.into(),
            kind: if acquire {
                EventKind::ResourceAcquired {
                    resource: resource.into(),
                }
            } else {
                EventKind::ResourceReleased {
                    resource: resource.into(),
                }
            },
        });
        Ok(())
    }
    fn phase(
        &mut self,
        tick: Tick,
        id: &str,
        phase: Phase,
        duration: Option<Tick>,
        events: &mut Vec<Event>,
    ) -> Result<(), Rejection> {
        let due_tick = duration
            .map(|d| tick.checked_add(d).ok_or(Rejection::TimeOverflow))
            .transpose()?;
        let flight = self.flights.get_mut(id).expect("known flight");
        events.push(Event {
            tick,
            flight_id: id.into(),
            kind: EventKind::PhaseChanged {
                from: flight.phase,
                to: phase,
            },
        });
        if phase == Phase::Holding && flight.phase == Phase::Inbound {
            flight.holding_started_tick = Some(tick);
        }
        flight.phase = phase;
        flight.phase_started_tick = tick;
        flight.due_tick = due_tick;
        Ok(())
    }
    fn advance(&mut self, tick: Tick, events: &mut Vec<Event>) -> Result<(), Rejection> {
        if self.surface.as_ref().is_some_and(|s| s.following()) {
            let previous = self.surface.as_ref().unwrap().tick;
            if tick < previous || tick - previous > 100_000 {
                return Err(Rejection::InvalidScenario {
                    reason: "invalid rolling taxi time step".into(),
                });
            }
            for now in previous + 1..=tick {
                let updates = self.surface.as_mut().unwrap().step_taxi(&self.flights)?;
                for (id, motion) in updates {
                    let phase = self.flights[&id].phase;
                    let exited = phase == Phase::ExitingRunway
                        && motion.progress_m >= self.surface.as_ref().unwrap().exit_end(&id);
                    let finished = motion.speed_mps == 0.0
                        && (motion.progress_m
                            - self.surface.as_ref().unwrap().taxi_end(&id, phase))
                        .abs()
                            < 1e-6;
                    self.flights.get_mut(&id).unwrap().taxi_motion = Some(motion);
                    if exited {
                        self.resource(now, &id, &self.runway.clone(), false, events)?;
                        self.phase(now, &id, Phase::TaxiingIn, None, events)?;
                    }
                    if finished {
                        let next = if phase == Phase::TaxiingOut {
                            Phase::HoldingShort
                        } else {
                            let progress =
                                self.flights[&id].taxi_motion.as_ref().unwrap().progress_m;
                            self.surface.as_mut().unwrap().parked(&id, progress)?;
                            Phase::Parked
                        };
                        self.phase(now, &id, next, None, events)?;
                    }
                }
                self.surface.as_mut().unwrap().tick = now;
                self.advance_timed(now, events)?;
            }
        }
        self.advance_timed(tick, events)
    }
    fn advance_timed(&mut self, tick: Tick, events: &mut Vec<Event>) -> Result<(), Rejection> {
        while let Some((due, id)) = self.next_due().filter(|(due, _)| *due <= tick) {
            let f = self.flights[&id].clone();
            if let Some(surface) = &mut self.surface {
                surface.advance(&id, &f, due)?;
            }
            let runway = self.runway.clone();
            let (phase, duration) = match f.phase {
                Phase::PushingBack => {
                    self.resource(due, &id, &stand_key(&f.plan.origin_stand), false, events)?;
                    // The surface remains reserved while waiting for taxi permission.
                    (Phase::AwaitingTaxi, None)
                }
                Phase::TaxiingOut => {
                    self.resource(due, &id, "surface", false, events)?;
                    (Phase::HoldingShort, None)
                }
                Phase::TakingOff => {
                    if let Some(surface) = &mut self.surface {
                        surface.departed(&id)?;
                    }
                    self.resource(due, &id, &runway, false, events)?;
                    (
                        if f.plan.kind == FlightKind::Departure {
                            Phase::Departing
                        } else {
                            Phase::Circuit
                        },
                        Some(f.plan.durations.circuit),
                    )
                }
                Phase::Inbound | Phase::Holding => (
                    Phase::Holding,
                    Some(f.plan.arrival_profile.as_ref().unwrap().holding_seconds),
                ),
                Phase::ApproachCleared => (Phase::Landing, Some(f.plan.durations.landing)),
                Phase::Circuit => (Phase::AwaitingLanding, None),
                Phase::Departing => (Phase::Departed, None),
                Phase::Landing => (Phase::AwaitingTaxiIn, None),
                Phase::ExitingRunway => {
                    self.resource(due, &id, &runway, false, events)?;
                    (Phase::TaxiingIn, Some(f.plan.durations.taxi_in))
                }
                Phase::TaxiingIn => {
                    self.resource(due, &id, "surface", false, events)?;
                    (Phase::Parked, None)
                }
                _ => unreachable!("only movement stages have deadlines"),
            };
            self.phase(due, &id, phase, duration, events)?;
        }
        if let Some(surface) = &mut self.surface {
            for (id, flight) in &self.flights {
                surface.advance(id, flight, tick)?;
            }
        }
        let ready: Vec<_> = self
            .flights
            .iter()
            .filter(|(_, f)| f.phase == Phase::Scheduled && f.plan.release_tick <= tick)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ready {
            let mut proposal = self.clone();
            let mut spawned = Vec::new();
            if proposal.flights[&id].plan.kind == FlightKind::Arrival {
                let duration = proposal.flights[&id].plan.durations.circuit;
                proposal.phase(tick, &id, Phase::Inbound, Some(duration), &mut spawned)?;
                *self = proposal;
                events.extend(spawned);
                continue;
            }
            let stand = stand_key(&proposal.flights[&id].plan.origin_stand);
            let result = (|| {
                proposal.resource(tick, &id, &stand, true, &mut spawned)?;
                if let Some(surface) = &mut proposal.surface {
                    surface.spawn(&id)?;
                }
                proposal.phase(tick, &id, Phase::AtStand, None, &mut spawned)
            })();
            match result {
                Ok(()) => {
                    *self = proposal;
                    events.extend(spawned);
                }
                Err(Rejection::ResourceBusy { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    fn clear(
        &mut self,
        tick: Tick,
        id: &str,
        permission: Permission,
        events: &mut Vec<Event>,
    ) -> Result<(), Rejection> {
        let flight = self
            .flights
            .get(id)
            .ok_or_else(|| Rejection::UnknownFlight {
                flight_id: id.into(),
            })?
            .clone();
        if flight.phase == Phase::AtStand && tick < flight.plan.release_tick {
            return Err(Rejection::NotReleased {
                release_tick: flight.plan.release_tick,
            });
        }
        if !flight.pending_permissions(tick).contains(&permission) {
            return Err(Rejection::WrongPhase {
                phase: flight.phase,
                permission,
            });
        }
        if let Some(surface) = &mut self.surface {
            surface.clear(id, permission)?;
            if flight.plan.kind == FlightKind::Arrival && permission == Permission::Land {
                surface.reserve_arrival_exit(id)?;
            }
        }
        let d = &flight.plan.durations;
        let runway = self.runway.clone();
        let (phase, duration) = match permission {
            Permission::Hold => {
                events.push(Event {
                    tick,
                    flight_id: id.into(),
                    kind: EventKind::ClearanceAccepted {
                        permission,
                        wait_ticks: 0,
                    },
                });
                return Ok(());
            }
            Permission::Pushback => {
                self.resource(tick, id, "surface", true, events)?;
                (Phase::PushingBack, d.pushback)
            }
            Permission::TaxiOut => (Phase::TaxiingOut, d.taxi_out),
            Permission::Takeoff => {
                self.resource(tick, id, &runway, true, events)?;
                (Phase::TakingOff, d.takeoff)
            }
            Permission::Land => {
                if flight.plan.kind == FlightKind::Arrival {
                    self.resource(tick, id, "surface", true, events)?;
                }
                // Reserve a destination before entering the runway. Both acquisitions
                // are atomic because the model works on a private cloned proposal.
                self.resource(
                    tick,
                    id,
                    &stand_key(&flight.plan.destination_stand),
                    true,
                    events,
                )?;
                self.resource(tick, id, &runway, true, events)?;
                if flight.phase == Phase::Holding && tick > flight.phase_started_tick {
                    (Phase::ApproachCleared, flight.due_tick.unwrap() - tick)
                } else {
                    (Phase::Landing, d.landing)
                }
            }
            Permission::TaxiIn => {
                if flight.plan.kind != FlightKind::Arrival {
                    self.resource(tick, id, "surface", true, events)?;
                }
                (Phase::ExitingRunway, d.runway_exit)
            }
        };
        events.push(Event {
            tick,
            flight_id: id.into(),
            kind: EventKind::ClearanceAccepted {
                permission,
                wait_ticks: tick
                    - flight
                        .holding_started_tick
                        .filter(|_| permission == Permission::Land)
                        .unwrap_or(flight.phase_started_tick)
                        .max(flight.plan.release_tick),
            },
        });
        let motion = if matches!(permission, Permission::TaxiOut | Permission::TaxiIn) {
            self.surface
                .as_ref()
                .and_then(|s| s.initial_motion(id, phase))
        } else {
            None
        };
        let duration = if motion.is_some() {
            None
        } else {
            Some(duration)
        };
        self.flights.get_mut(id).unwrap().taxi_motion = motion;
        self.phase(tick, id, phase, duration, events)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Advance,
    Clear {
        flight_id: String,
        permission: Permission,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub tick: Tick,
    pub flight_id: String,
    pub kind: EventKind,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    SurfaceChanged {
        section: String,
        reserved_by: Option<String>,
        occupied_by: Option<String>,
    },
    ResourceAcquired {
        resource: String,
    },
    ResourceReleased {
        resource: String,
    },
    ClearanceAccepted {
        permission: Permission,
        wait_ticks: Tick,
    },
    PhaseChanged {
        from: Phase,
        to: Phase,
    },
}

pub struct AirportModel;
impl Model for AirportModel {
    type State = State;
    type Action = Action;
    type Event = Event;
    type Error = Rejection;
    fn transition(
        state: &State,
        tick: Tick,
        action: &Action,
    ) -> Result<(State, Vec<Event>), Rejection> {
        let mut next = state.clone();
        let mut events = Vec::new();
        let before = state.surface_claims();
        match action {
            Action::Advance => next.advance(tick, &mut events)?,
            Action::Clear {
                flight_id,
                permission,
            } => {
                if let Some((due, _)) = state.next_due().filter(|(due, _)| *due <= tick) {
                    return Err(Rejection::AdvanceRequired { tick: due });
                }
                if let Some(surface) = state.surface.as_ref().filter(|s| s.following()) {
                    if tick > surface.tick {
                        return Err(Rejection::AdvanceRequired {
                            tick: surface.tick + 1,
                        });
                    }
                }
                next.clear(tick, flight_id, *permission, &mut events)?;
            }
        }
        let after = next.surface_claims();
        for section in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            if before.get(section) != after.get(section) {
                let claim = after.get(section).cloned().unwrap_or_default();
                events.push(Event {
                    tick,
                    flight_id: claim
                        .reserved_by
                        .clone()
                        .or_else(|| before[section].reserved_by.clone())
                        .unwrap_or_default(),
                    kind: EventKind::SurfaceChanged {
                        section: section.clone(),
                        reserved_by: claim.reserved_by,
                        occupied_by: claim.occupied_by,
                    },
                });
            }
        }
        Ok((next, events))
    }
}

/// Both accepted and held requests are retained, so replay checks the waiting
/// decisions as well as movements. No model calls or wall clock are involved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Attempt {
    Accepted {
        record: Record<Action, Event>,
    },
    Held {
        tick: Tick,
        action: Action,
        reason: Rejection,
    },
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Journal {
    pub version: u8,
    pub scenario: Scenario,
    pub attempts: Vec<Attempt>,
}
impl Journal {
    /// Query a recorded prefix. Later records are not checked here; readers
    /// accepting external journals should validate the full replay once first.
    pub fn replay_at(&self, tick: Tick) -> anyhow::Result<Simulation<State>> {
        self.replay_point(tick, false)
    }
    /// Inspect the decision point after movement but before the first clearance
    /// attempt at this tick. This does not undo earlier ticks' clearances.
    pub fn replay_before_clearances(&self, tick: Tick) -> anyhow::Result<Simulation<State>> {
        self.replay_point(tick, true)
    }
    fn replay_point(
        &self,
        tick: Tick,
        before_clearances: bool,
    ) -> anyhow::Result<Simulation<State>> {
        let at = |attempt: &Attempt| match attempt {
            Attempt::Accepted { record } => record.tick,
            Attempt::Held { tick, .. } => *tick,
        };
        anyhow::ensure!(
            tick <= self.attempts.last().map(at).unwrap_or(0),
            "tick exceeds recorded journal"
        );
        let prefix = Self {
            version: self.version,
            scenario: self.scenario.clone(),
            attempts: self
                .attempts
                .iter()
                .take_while(|a| {
                    if at(a) > tick {
                        return false;
                    }
                    let action = match a {
                        Attempt::Accepted { record } => &record.action,
                        Attempt::Held { action, .. } => action,
                    };
                    !(before_clearances && at(a) == tick && matches!(action, Action::Clear { .. }))
                })
                .cloned()
                .collect(),
        };
        let sim = prefix.replay()?;
        Ok(sim
            .propose::<AirportModel>(tick, Action::Advance)
            .map_err(|e| anyhow::anyhow!("cannot query state: {e:?}"))?
            .0)
    }
    pub fn replay(&self) -> anyhow::Result<Simulation<State>> {
        anyhow::ensure!(self.version == 1, "unsupported airport journal version");
        let mut sim = Simulation::new(
            State::from_scenario(&self.scenario)
                .map_err(|e| anyhow::anyhow!("invalid scenario: {e:?}"))?,
        );
        let mut last_tick = 0;
        for attempt in &self.attempts {
            let tick = match attempt {
                Attempt::Accepted { record } => record.tick,
                Attempt::Held { tick, .. } => *tick,
            };
            anyhow::ensure!(tick >= last_tick, "journal attempts are out of order");
            last_tick = tick;
            match attempt {
                Attempt::Accepted { record } => {
                    sim = sim
                        .replay::<AirportModel>(record)
                        .map_err(|e| anyhow::anyhow!("replay mismatch: {e:?}"))?
                }
                Attempt::Held {
                    tick,
                    action,
                    reason,
                } => {
                    anyhow::ensure!(
                        matches!(reason, Rejection::ResourceBusy { .. }),
                        "invalid held reason"
                    );
                    anyhow::ensure!(
                        sim.propose::<AirportModel>(*tick, action.clone())
                            == Err(shadow_sim_core::Error::Domain(reason.clone())),
                        "held decision mismatch"
                    );
                }
            }
        }
        Ok(sim)
    }
}

/// Earliest event/release first, with stable flight-ID order at each tick.
/// This is a transparent baseline, not an optimizer or a fairness guarantee.
pub fn run_scripted(
    scenario: Scenario,
    until: Tick,
) -> anyhow::Result<(Simulation<State>, Journal)> {
    run_policy(scenario, until, false)
}

/// Stable flight-ID order with a pure transition preflight: busy resources are
/// skipped instead of submitting doomed requests. No lookahead or optimization.
pub fn run_resource_aware(
    scenario: Scenario,
    until: Tick,
) -> anyhow::Result<(Simulation<State>, Journal)> {
    run_policy(scenario, until, true)
}

fn run_policy(
    scenario: Scenario,
    until: Tick,
    skip_busy: bool,
) -> anyhow::Result<(Simulation<State>, Journal)> {
    let mut sim = Simulation::new(
        State::from_scenario(&scenario).map_err(|e| anyhow::anyhow!("invalid scenario: {e:?}"))?,
    );
    let mut journal = Journal {
        version: 1,
        scenario,
        attempts: vec![],
    };
    let mut tick = 0;
    loop {
        let (next, record) = sim
            .propose::<AirportModel>(tick, Action::Advance)
            .map_err(|e| anyhow::anyhow!("advance failed: {e:?}"))?;
        journal.attempts.push(Attempt::Accepted { record });
        sim = next;
        if sim.state().taxi_deadlock().is_some() {
            break;
        }
        let requests: Vec<_> = sim
            .state()
            .flights
            .iter()
            .filter_map(|(id, f)| {
                f.pending_permission(tick).map(|permission| Action::Clear {
                    flight_id: id.clone(),
                    permission,
                })
            })
            .collect();
        for action in requests {
            if skip_busy {
                if let Action::Clear {
                    flight_id,
                    permission,
                } = &action
                {
                    let assessment = sim.state().assess_clearance(tick, flight_id, *permission);
                    if matches!(assessment.rejection, Some(Rejection::ResourceBusy { .. })) {
                        continue;
                    }
                }
            }
            match sim.propose::<AirportModel>(tick, action.clone()) {
                Ok((next, record)) => {
                    journal.attempts.push(Attempt::Accepted { record });
                    sim = next;
                }
                Err(shadow_sim_core::Error::Domain(reason @ Rejection::ResourceBusy { .. })) => {
                    if !skip_busy {
                        journal.attempts.push(Attempt::Held {
                            tick,
                            action,
                            reason,
                        });
                    }
                }
                Err(error) => anyhow::bail!("baseline decision failed: {error:?}"),
            }
        }
        if sim.state().complete() || tick == until {
            break;
        }
        // Section movement also releases resources between phase boundaries.
        let Some(next_tick) = sim.state().next_activity_tick(tick) else {
            break;
        };
        tick = next_tick.min(until);
    }
    Ok((sim, journal))
}
