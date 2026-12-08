//! Operational relationships derived from the same plans used by movement.
//! Shared resources describe potential contention, not a blanket prohibition on
//! simultaneous movement. Current clearance validity stays with AirportModel.
use crate::{
    ground::Position,
    operations::{Permission, Scenario},
    operations_surface::Route,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Stand,
    PushbackLimit,
    HoldingPoint,
    Runway,
    RunwayExit,
    ArrivalBoundary,
    GroundSection,
    CoarseSurface,
    NavigationFix,
    RunwayThreshold,
    ProcedureEntry,
    InstructionTermination,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    pub position: Option<Position>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Movement {
    pub id: String,
    pub flight_id: String,
    pub permission: Permission,
    /// Ordered clearance endpoints; intermediate nodes need not be stopping points.
    pub path: Vec<String>,
    pub requires: BTreeSet<String>,
    pub next_movement: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    SharedGround,
    SharedRunway,
    SharedStand,
    CommonClearancePoint,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Relationship {
    pub other_movement: String,
    pub other_flight: String,
    pub kind: RelationKind,
    pub shared_count: usize,
    /// A bounded sample; full resources are available on the movement nodes.
    pub examples: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Graph {
    pub edges: BTreeMap<String, crate::navigation_graph::Edge>,
    pub published_paths: BTreeMap<String, crate::navigation_graph::PublishedPath>,
    pub flight_routes: BTreeMap<String, crate::navigation_graph::FlightRoutes>,
    pub version: u8,
    pub nodes: BTreeMap<String, Node>,
    pub movements: BTreeMap<String, Movement>,
    pub relationships: BTreeMap<String, Vec<Relationship>>,
}
#[derive(Clone, Debug, Serialize)]
pub struct MovementSummary {
    pub id: String,
    pub flight_id: String,
    pub permission: Permission,
    pub path: Vec<String>,
    pub required_resources: usize,
    pub next_movement: Option<String>,
}
impl From<&Movement> for MovementSummary {
    fn from(m: &Movement) -> Self {
        Self {
            id: m.id.clone(),
            flight_id: m.flight_id.clone(),
            permission: m.permission,
            path: m.path.clone(),
            required_resources: m.requires.len(),
            next_movement: m.next_movement.clone(),
        }
    }
}
#[derive(Serialize)]
pub struct Summary<'a> {
    pub edges: &'a BTreeMap<String, crate::navigation_graph::Edge>,
    pub published_paths: &'a BTreeMap<String, crate::navigation_graph::PublishedPath>,
    pub flight_routes: &'a BTreeMap<String, crate::navigation_graph::FlightRoutes>,
    pub version: u8,
    pub nodes: Vec<&'a Node>,
    pub ground_section_count: usize,
    pub movements: Vec<MovementSummary>,
    pub relationships: &'a BTreeMap<String, Vec<Relationship>>,
}
pub fn permission_name(permission: Permission) -> &'static str {
    match permission {
        Permission::Hold => "hold",
        Permission::Pushback => "pushback",
        Permission::TaxiOut => "taxi_out",
        Permission::Takeoff => "takeoff",
        Permission::Land => "land",
        Permission::TaxiIn => "taxi_in",
    }
}
pub fn movement_id(flight: &str, permission: Permission) -> String {
    format!("{flight}/{}", permission_name(permission))
}
fn location(route: Option<&Route>, index: usize) -> Option<Position> {
    route.and_then(|r| r.anchors.get(index)).copied()
}
fn physical_id(kind: &str, position: Option<Position>, fallback: &str) -> String {
    match position {
        Some(p) => format!("{kind}/{:.7}/{:.7}", p.latitude_deg, p.longitude_deg),
        None => format!("{kind}/{fallback}"),
    }
}
impl Graph {
    /// Called only after the engine has validated the scenario and surface plan.
    pub(crate) fn build(scenario: &Scenario) -> Self {
        let mut graph = Self {
            version: 2,
            edges: BTreeMap::new(),
            published_paths: BTreeMap::new(),
            flight_routes: BTreeMap::new(),
            nodes: BTreeMap::new(),
            movements: BTreeMap::new(),
            relationships: BTreeMap::new(),
        };
        let runway = format!("runway/{}", scenario.runway);
        graph.node(&runway, NodeKind::Runway, &scenario.runway, None);
        for stand in &scenario.stands {
            graph.node(&format!("stand/{stand}"), NodeKind::Stand, stand, None);
        }
        if let Some(plan) = &scenario.surface {
            for section in &plan.sections {
                graph.node(&section.id, NodeKind::GroundSection, &section.id, None);
            }
        } else {
            graph.node(
                "surface",
                NodeKind::CoarseSurface,
                "Shared ground surface",
                None,
            );
        }
        for flight in &scenario.flights {
            let paths = scenario.surface.as_ref().map(|p| &p.flights[&flight.id]);
            let dep = paths.map(|p| &p.departure);
            let arr = paths.map(|p| &p.arrival);
            let origin = format!("stand/{}", flight.origin_stand);
            let dest = format!("stand/{}", flight.destination_stand);
            graph.node(
                &origin,
                NodeKind::Stand,
                &flight.origin_stand,
                location(dep, 0),
            );
            graph.node(
                &dest,
                NodeKind::Stand,
                &flight.destination_stand,
                location(arr, 2),
            );
            let push = physical_id("pushback_limit", location(dep, 1), &flight.origin_stand);
            let hold = physical_id("holding_point", location(dep, 2), &flight.id);
            let exit = physical_id("runway_exit", location(arr, 1), &flight.id);
            let approach = format!("arrival_boundary/{}", flight.id);
            graph.node(
                &push,
                NodeKind::PushbackLimit,
                &format!("{} pushback limit", flight.origin_stand),
                location(dep, 1),
            );
            graph.node(
                &hold,
                NodeKind::HoldingPoint,
                &format!("{} holding point", scenario.runway),
                location(dep, 2),
            );
            graph.node(
                &exit,
                NodeKind::RunwayExit,
                &format!("{} exit to taxi route", scenario.runway),
                location(arr, 1),
            );
            if flight.kind != crate::operations::FlightKind::Departure {
                graph.node(
                    &approach,
                    NodeKind::ArrivalBoundary,
                    &format!("{} arrival boundary", flight.id),
                    None,
                );
            }
            let permissions = [
                Permission::Pushback,
                Permission::TaxiOut,
                Permission::Takeoff,
                Permission::Land,
                Permission::TaxiIn,
            ];
            let paths = [
                vec![origin, push.clone()],
                vec![push, hold.clone()],
                vec![hold, runway.clone()],
                vec![approach, runway.clone()],
                vec![runway.clone(), exit, dest.clone()],
            ];
            for (index, (permission, path)) in permissions.into_iter().zip(paths).enumerate() {
                if (flight.kind == crate::operations::FlightKind::Arrival
                    && matches!(
                        permission,
                        Permission::Pushback | Permission::TaxiOut | Permission::Takeoff
                    ))
                    || (flight.kind == crate::operations::FlightKind::Departure
                        && matches!(permission, Permission::Land | Permission::TaxiIn))
                {
                    continue;
                }
                let mut requires = scenario
                    .surface
                    .as_ref()
                    .map(|p| p.required_sections(&flight.id, permission))
                    .unwrap_or_else(|| {
                        if matches!(
                            permission,
                            Permission::Pushback | Permission::TaxiOut | Permission::TaxiIn
                        ) {
                            BTreeSet::from(["surface".into()])
                        } else {
                            BTreeSet::new()
                        }
                    });
                if flight.kind == crate::operations::FlightKind::Arrival
                    && permission == Permission::Land
                {
                    if let Some(plan) = &scenario.surface {
                        requires.extend(plan.required_sections(&flight.id, Permission::TaxiIn));
                    } else {
                        requires.insert("surface".into());
                    }
                }
                if matches!(permission, Permission::Takeoff | Permission::Land) {
                    requires.insert(runway.clone());
                }
                if permission == Permission::Land {
                    requires.insert(dest.clone());
                }
                let id = movement_id(&flight.id, permission);
                graph.movements.insert(
                    id.clone(),
                    Movement {
                        id,
                        flight_id: flight.id.clone(),
                        permission,
                        path,
                        requires,
                        next_movement: permissions
                            .get(index + 1)
                            .filter(|_| {
                                !(flight.kind == crate::operations::FlightKind::Departure
                                    && permission == Permission::Takeoff)
                            })
                            .map(|p| movement_id(&flight.id, *p)),
                    },
                );
            }
        }
        for flight in &scenario.flights {
            if let Some(profile) = &flight.arrival_profile {
                let fix = format!("arrival_boundary/{}", flight.id);
                graph.node(
                    &fix,
                    NodeKind::ArrivalBoundary,
                    "Synthetic hold / approach entry",
                    Some(crate::ground::Position {
                        latitude_deg: profile.entry_latitude_deg,
                        longitude_deg: profile.entry_longitude_deg,
                    }),
                );
                let id = movement_id(&flight.id, Permission::Hold);
                graph.movements.insert(
                    id.clone(),
                    Movement {
                        id,
                        flight_id: flight.id.clone(),
                        permission: Permission::Hold,
                        path: vec![fix.clone(), fix],
                        requires: Default::default(),
                        next_movement: Some(movement_id(&flight.id, Permission::Land)),
                    },
                );
            }
        }
        for a in graph.movements.values() {
            let mut relations = vec![];
            for b in graph
                .movements
                .values()
                .filter(|b| b.flight_id != a.flight_id)
            {
                let common: Vec<_> = a.requires.intersection(&b.requires).collect();
                for (kind, node_kind) in [
                    (RelationKind::SharedGround, NodeKind::GroundSection),
                    (RelationKind::SharedRunway, NodeKind::Runway),
                    (RelationKind::SharedStand, NodeKind::Stand),
                ] {
                    let resources: Vec<String> = common
                        .iter()
                        .filter(|id| {
                            graph.nodes[**id].kind == node_kind
                                || (node_kind == NodeKind::GroundSection
                                    && graph.nodes[**id].kind == NodeKind::CoarseSurface)
                        })
                        .map(|id| (*id).clone())
                        .collect();
                    if !resources.is_empty() {
                        relations.push(Relationship {
                            other_movement: b.id.clone(),
                            other_flight: b.flight_id.clone(),
                            kind,
                            shared_count: resources.len(),
                            examples: resources.into_iter().take(4).collect(),
                        });
                    }
                }
                if a.path.last() == b.path.last() {
                    relations.push(Relationship {
                        other_movement: b.id.clone(),
                        other_flight: b.flight_id.clone(),
                        kind: RelationKind::CommonClearancePoint,
                        shared_count: 1,
                        examples: vec![a.path.last().unwrap().clone()],
                    });
                }
            }
            graph.relationships.insert(a.id.clone(), relations);
        }
        graph.connect_routes(scenario);
        graph
    }
    pub(crate) fn node(
        &mut self,
        id: &str,
        kind: NodeKind,
        label: &str,
        position: Option<Position>,
    ) {
        self.nodes
            .entry(id.into())
            .and_modify(|n| {
                if position.is_some() {
                    n.position = position;
                }
            })
            .or_insert(Node {
                id: id.into(),
                kind,
                label: label.into(),
                position,
            });
    }
    pub fn summary(&self) -> Summary<'_> {
        Summary {
            edges: &self.edges,
            published_paths: &self.published_paths,
            flight_routes: &self.flight_routes,
            version: self.version,
            nodes: self
                .nodes
                .values()
                .filter(|n| n.kind != NodeKind::GroundSection)
                .collect(),
            ground_section_count: self
                .nodes
                .values()
                .filter(|n| n.kind == NodeKind::GroundSection)
                .count(),
            movements: self.movements.values().map(MovementSummary::from).collect(),
            relationships: &self.relationships,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Blocker {
    pub owner: String,
    pub occupied_section_count: usize,
    pub reserved_section_count: usize,
    /// At most six examples; counts cover the entire blocking set.
    pub occupied_sections: Vec<String>,
    pub reserved_sections: Vec<String>,
    pub other_resources: Vec<String>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Assessment {
    pub tick: u64,
    pub flight_id: String,
    pub permission: Permission,
    pub allowed: bool,
    pub rejection: Option<crate::operations::Rejection>,
    pub movement: Option<MovementSummary>,
    pub blockers: Vec<Blocker>,
    pub relationships: Vec<Relationship>,
    pub downstream: Option<MovementSummary>,
    pub downstream_relationships: Vec<Relationship>,
    pub explanation: String,
}
