//! Typed connections extending the operational graph into published airspace.
//! Connectivity expresses relationships, not clearance or geometric executability.
use crate::{
    ground::Position,
    operations::Scenario,
    operations_graph::{Graph, NodeKind},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    #[serde(flatten)]
    pub kind: EdgeKind,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeKind {
    /// Clearance-scale path; detailed occupied cells remain movement resources.
    ClearanceMovement {
        movement_id: String,
    },
    /// Relates a physical threshold to its runway resource, not a flight leg.
    RunwayThreshold,
    SyntheticInbound,
    ProcedureLeg(Box<ProcedureLeg>),
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProcedureLeg {
    pub branch_id: String,
    pub sequence: u16,
    pub path_terminator: String,
    pub guidance: String,
    pub magnetic_course_tenths_deg: String,
    pub altitude_description: String,
    pub altitude_1_ft_or_fl: String,
    pub altitude_2_ft_or_fl: String,
    pub speed_limit_kt: String,
    pub turn_direction: String,
    pub vertical_angle_hundredths_deg: String,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PublishedPath {
    pub edges: Vec<String>,
    pub cycle: String,
    pub source_sha256: String,
    pub execution: String,
}
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlightRoutes {
    pub departure: String,
    pub approach: String,
    pub departure_execution: String,
}
pub fn movement_edge(movement: &str, index: usize) -> String {
    format!("movement/{movement}/{index}")
}
impl Graph {
    pub(crate) fn connect_routes(&mut self, scenario: &Scenario) {
        for m in self.movements.values() {
            for (i, pair) in m.path.windows(2).enumerate() {
                let id = movement_edge(&m.id, i);
                self.edges.insert(
                    id.clone(),
                    Edge {
                        id,
                        from: pair[0].clone(),
                        to: pair[1].clone(),
                        kind: EdgeKind::ClearanceMovement {
                            movement_id: m.id.clone(),
                        },
                    },
                );
            }
        }
        for flight in &scenario.flights {
            if let Some(profile) = &flight.arrival_profile {
                let entry = profile.inbound(0.0);
                let from = format!("inbound_entry/{}", flight.id);
                self.node(
                    &from,
                    NodeKind::ArrivalBoundary,
                    "Synthetic inbound spawn",
                    Some(Position {
                        latitude_deg: entry.latitude_deg,
                        longitude_deg: entry.longitude_deg,
                    }),
                );
                let id = format!("inbound/{}", flight.id);
                self.edges.insert(
                    id.clone(),
                    Edge {
                        id,
                        from,
                        to: format!("arrival_boundary/{}", flight.id),
                        kind: EdgeKind::SyntheticInbound,
                    },
                );
            }
        }
        let Some(context) = &scenario.procedures else {
            return;
        };
        let catalog = &context.catalog;
        let selected: BTreeSet<_> = context
            .flight_routes
            .values()
            .flat_map(|r| [&r.departure, &r.approach])
            .collect();
        for id in selected {
            let branch = catalog.branch(id).expect("validated route intent");
            let runway = format!("runway/{}", scenario.runway);
            let mut previous = if branch.kind == "departure" {
                runway.clone()
            } else {
                let id = format!("procedure_entry/{}", branch.id);
                self.node(&id, NodeKind::ProcedureEntry, &branch.id, None);
                id
            };
            let mut edges = vec![];
            for (index, leg) in branch.legs.iter().enumerate() {
                let to = if let Some(fix) = &leg.fix {
                    let threshold = fix.id == format!("RW{}", scenario.runway);
                    let id = format!(
                        "{}/{}/{:.7}/{:.7}",
                        if threshold {
                            "runway_threshold"
                        } else {
                            "navigation_fix"
                        },
                        fix.id,
                        fix.latitude_deg,
                        fix.longitude_deg
                    );
                    self.node(
                        &id,
                        if threshold {
                            NodeKind::RunwayThreshold
                        } else {
                            NodeKind::NavigationFix
                        },
                        &fix.id,
                        Some(Position {
                            latitude_deg: fix.latitude_deg,
                            longitude_deg: fix.longitude_deg,
                        }),
                    );
                    if threshold {
                        let link = format!("threshold_link/{id}");
                        self.edges.insert(
                            link.clone(),
                            Edge {
                                id: link,
                                from: id.clone(),
                                to: runway.clone(),
                                kind: EdgeKind::RunwayThreshold,
                            },
                        );
                    }
                    id
                } else {
                    let id = format!("procedure_termination/{}/{:03}", branch.id, leg.sequence);
                    self.node(
                        &id,
                        NodeKind::InstructionTermination,
                        &format!("{} {} termination", branch.procedure, leg.path_terminator),
                        None,
                    );
                    id
                };
                let guidance = context.guidance_label(branch, index);
                let edge_id = format!("procedure/{}/{:03}", branch.id, leg.sequence);
                self.edges.insert(
                    edge_id.clone(),
                    Edge {
                        id: edge_id.clone(),
                        from: previous,
                        to: to.clone(),
                        kind: EdgeKind::ProcedureLeg(Box::new(ProcedureLeg {
                            branch_id: branch.id.clone(),
                            sequence: leg.sequence,
                            path_terminator: leg.path_terminator.clone(),
                            guidance: guidance.into(),
                            magnetic_course_tenths_deg: leg.magnetic_course.clone(),
                            altitude_description: leg.altitude_description.clone(),
                            altitude_1_ft_or_fl: leg.altitude_1.clone(),
                            altitude_2_ft_or_fl: leg.altitude_2.clone(),
                            speed_limit_kt: leg.speed_limit.clone(),
                            turn_direction: leg.turn_direction.clone(),
                            vertical_angle_hundredths_deg: leg.vertical_angle.clone(),
                        })),
                    },
                );
                edges.push(edge_id);
                previous = to;
            }
            self.published_paths.insert(
                branch.id.clone(),
                PublishedPath {
                    edges,
                    cycle: catalog.cycle.clone(),
                    source_sha256: catalog.data_sha256.clone(),
                    execution: if context.departure_configured(&branch.id) {
                        "departure_profile_configured".into()
                    } else {
                        "reference_only".into()
                    },
                },
            );
        }
        self.flight_routes = context
            .flight_routes
            .iter()
            .map(|(id, r)| {
                (
                    id.clone(),
                    FlightRoutes {
                        departure: r.departure.clone(),
                        approach: r.approach.clone(),
                        departure_execution: if r.departure_profile.is_some() {
                            "profile_configured".into()
                        } else {
                            "reference_only".into()
                        },
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
    }
}
