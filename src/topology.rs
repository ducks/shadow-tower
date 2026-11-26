//! Source-independent, versioned airport ground topology.
//!
//! This model does not import provider data or claim that an edge is safe or
//! operationally usable. Connectivity is structural and must be validated
//! against source data and airport-specific constraints before use.
use crate::ground::{self, GroundRoute, Position, RouteError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Provenance {
    pub source: String,
    pub source_version: String,
    pub transformation: String,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Gate,
    Taxiway,
    Runway,
    Junction,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub position: Position,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub one_way: bool,
    /// True when an importer inferred the connection instead of sourcing it.
    #[serde(default)]
    pub inferred: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AirportTopology {
    pub version: u32,
    pub airport_id: String,
    pub provenance: Provenance,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TopologyError {
    UnsupportedVersion,
    MissingAirportId,
    MissingProvenance,
    NoNodes,
    InvalidNode(String),
    DuplicateNode(String),
    UnknownNode(String),
    InvalidEdge(String, String),
    DuplicateEdge(String, String),
    NoRoute(String, String),
    Movement(RouteError),
}

/// A structurally valid model with deterministic routing indexes.
pub struct GroundGraph {
    nodes: BTreeMap<String, Position>,
    outgoing: BTreeMap<String, Vec<(String, f64)>>,
    neighbors: BTreeMap<String, BTreeSet<String>>,
    inferred: BTreeSet<(String, String)>,
}

impl GroundGraph {
    /// Validate a model and index it without dropping disconnected features.
    pub fn from_topology(topology: &AirportTopology) -> Result<Self, TopologyError> {
        if topology.version != 1 {
            return Err(TopologyError::UnsupportedVersion);
        }
        if topology.airport_id.trim().is_empty() {
            return Err(TopologyError::MissingAirportId);
        }
        if topology.provenance.source.trim().is_empty()
            || topology.provenance.source_version.trim().is_empty()
            || topology.provenance.transformation.trim().is_empty()
        {
            return Err(TopologyError::MissingProvenance);
        }
        if topology.nodes.is_empty() {
            return Err(TopologyError::NoNodes);
        }
        let mut nodes = BTreeMap::new();
        for node in &topology.nodes {
            let p = node.position;
            if node.id.trim().is_empty()
                || !p.latitude_deg.is_finite()
                || !p.longitude_deg.is_finite()
                || !(-90.0..=90.0).contains(&p.latitude_deg)
                || !(-180.0..=180.0).contains(&p.longitude_deg)
            {
                return Err(TopologyError::InvalidNode(node.id.clone()));
            }
            if nodes.insert(node.id.clone(), p).is_some() {
                return Err(TopologyError::DuplicateNode(node.id.clone()));
            }
        }
        let mut outgoing: BTreeMap<String, Vec<(String, f64)>> =
            nodes.keys().map(|id| (id.clone(), vec![])).collect();
        let mut neighbors: BTreeMap<String, BTreeSet<String>> = nodes
            .keys()
            .map(|id| (id.clone(), BTreeSet::new()))
            .collect();
        let mut arcs = BTreeSet::new();
        let mut inferred = BTreeSet::new();
        for edge in &topology.edges {
            let a = *nodes
                .get(&edge.from)
                .ok_or_else(|| TopologyError::UnknownNode(edge.from.clone()))?;
            let b = *nodes
                .get(&edge.to)
                .ok_or_else(|| TopologyError::UnknownNode(edge.to.clone()))?;
            let length = ground::distance(a, b);
            if edge.from == edge.to || length < 0.001 {
                return Err(TopologyError::InvalidEdge(
                    edge.from.clone(),
                    edge.to.clone(),
                ));
            }
            let mut add_arc = |from: &String, to: &String| -> Result<(), TopologyError> {
                if !arcs.insert((from.clone(), to.clone())) {
                    return Err(TopologyError::DuplicateEdge(from.clone(), to.clone()));
                }
                outgoing
                    .get_mut(from)
                    .expect("validated node")
                    .push((to.clone(), length));
                Ok(())
            };
            add_arc(&edge.from, &edge.to)?;
            if !edge.one_way {
                add_arc(&edge.to, &edge.from)?;
            }
            if edge.inferred {
                inferred.insert((edge.from.clone(), edge.to.clone()));
                if !edge.one_way {
                    inferred.insert((edge.to.clone(), edge.from.clone()));
                }
            }
            neighbors
                .get_mut(&edge.from)
                .expect("validated node")
                .insert(edge.to.clone());
            neighbors
                .get_mut(&edge.to)
                .expect("validated node")
                .insert(edge.from.clone());
        }
        for links in outgoing.values_mut() {
            links.sort_by(|a, b| a.0.cmp(&b.0));
        }
        Ok(Self {
            nodes,
            outgoing,
            neighbors,
            inferred,
        })
    }

    /// Return the inferred directed legs of a path for inspection.
    pub fn inferred_legs(&self, path: &[String]) -> Result<Vec<(String, String)>, TopologyError> {
        let mut inferred = Vec::new();
        for pair in path.windows(2) {
            let links = self
                .outgoing
                .get(&pair[0])
                .ok_or_else(|| TopologyError::UnknownNode(pair[0].clone()))?;
            if !links.iter().any(|(id, _)| id == &pair[1]) {
                return Err(TopologyError::NoRoute(pair[0].clone(), pair[1].clone()));
            }
            let leg = (pair[0].clone(), pair[1].clone());
            if self.inferred.contains(&leg) {
                inferred.push(leg);
            }
        }
        Ok(inferred)
    }

    /// Weakly connected components, sorted by node ID; one-way edges are
    /// treated as undirected only for this diagnostic.
    pub fn components(&self) -> Vec<Vec<String>> {
        let mut remaining: BTreeSet<_> = self.nodes.keys().cloned().collect();
        let mut components = Vec::new();
        while let Some(start) = remaining.pop_first() {
            let mut stack = vec![start];
            let mut component = Vec::new();
            while let Some(id) = stack.pop() {
                component.push(id.clone());
                for neighbor in &self.neighbors[&id] {
                    if remaining.remove(neighbor) {
                        stack.push(neighbor.clone());
                    }
                }
            }
            component.sort();
            components.push(component);
        }
        components
    }

    /// Shortest route by geometric length. Direction is enforced; operational
    /// restrictions, closures, and aircraft-specific limits are not modeled.
    pub fn shortest_path(&self, start: &str, goal: &str) -> Result<Vec<String>, TopologyError> {
        if !self.nodes.contains_key(start) {
            return Err(TopologyError::UnknownNode(start.into()));
        }
        if !self.nodes.contains_key(goal) {
            return Err(TopologyError::UnknownNode(goal.into()));
        }
        let mut distance = BTreeMap::from([(start.to_owned(), 0.0_f64)]);
        let mut previous: BTreeMap<String, String> = BTreeMap::new();
        let mut visited = BTreeSet::new();
        loop {
            let next = distance
                .iter()
                .filter(|(id, _)| !visited.contains(*id))
                .min_by(|a, b| a.1.total_cmp(b.1).then_with(|| a.0.cmp(b.0)))
                .map(|(id, d)| (id.clone(), *d));
            let Some((id, cost)) = next else {
                return Err(TopologyError::NoRoute(start.into(), goal.into()));
            };
            if id == goal {
                let mut path = vec![id];
                while let Some(parent) = previous.get(path.last().expect("path has goal")) {
                    path.push(parent.clone());
                }
                path.reverse();
                return Ok(path);
            }
            visited.insert(id.clone());
            for (target, weight) in &self.outgoing[&id] {
                if visited.contains(target) {
                    continue;
                }
                let candidate = cost + weight;
                if distance.get(target).is_none_or(|old| candidate < *old) {
                    distance.insert(target.clone(), candidate);
                    previous.insert(target.clone(), id.clone());
                }
            }
        }
    }

    /// Convert a path into the separate constant-speed movement model.
    pub fn movement_route(
        &self,
        path: &[String],
        speed_mps: f64,
    ) -> Result<GroundRoute, TopologyError> {
        // Verify each leg is an actual directed graph edge; callers may provide
        // paths other than those returned by shortest_path.
        for pair in path.windows(2) {
            let links = self
                .outgoing
                .get(&pair[0])
                .ok_or_else(|| TopologyError::UnknownNode(pair[0].clone()))?;
            if !links.iter().any(|(id, _)| id == &pair[1]) {
                return Err(TopologyError::NoRoute(pair[0].clone(), pair[1].clone()));
            }
        }
        let positions = path
            .iter()
            .map(|id| {
                self.nodes
                    .get(id)
                    .copied()
                    .ok_or_else(|| TopologyError::UnknownNode(id.clone()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        GroundRoute::new(positions, speed_mps).map_err(TopologyError::Movement)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(id: &str, lat: f64, lon: f64, kind: NodeKind) -> Node {
        Node {
            id: id.into(),
            kind,
            position: Position {
                latitude_deg: lat,
                longitude_deg: lon,
            },
        }
    }
    fn edge(from: &str, to: &str, one_way: bool) -> Edge {
        Edge {
            from: from.into(),
            to: to.into(),
            one_way,
            inferred: false,
        }
    }
    fn fixture() -> AirportTopology {
        AirportTopology {
            version: 1,
            airport_id: "TEST".into(),
            provenance: Provenance {
                source: "synthetic".into(),
                source_version: "1".into(),
                transformation: "fixture-v1".into(),
                limitations: vec!["not a real airport".into()],
            },
            nodes: vec![
                node("gate", 45.0, -122.0, NodeKind::Gate),
                node("junction", 45.001, -122.0, NodeKind::Junction),
                node("runway", 45.002, -122.0, NodeKind::Runway),
                node("remote", 45.1, -122.0, NodeKind::Gate),
            ],
            edges: vec![
                edge("gate", "junction", false),
                edge("junction", "runway", true),
            ],
        }
    }
    #[test]
    fn route_and_components_respect_direction() {
        let graph = GroundGraph::from_topology(&fixture()).unwrap();
        assert_eq!(
            graph.components(),
            vec![vec!["gate", "junction", "runway"], vec!["remote"]]
        );
        let path = graph.shortest_path("gate", "runway").unwrap();
        assert_eq!(path, ["gate", "junction", "runway"]);
        assert_eq!(
            graph.shortest_path("runway", "gate"),
            Err(TopologyError::NoRoute("runway".into(), "gate".into()))
        );
        assert!(matches!(
            graph.shortest_path("gate", "remote"),
            Err(TopologyError::NoRoute(..))
        ));
        let route = graph.movement_route(&path, 5.0).unwrap();
        assert!(!route.sample(0.0).unwrap().complete);
        assert!(route.sample(route.duration_seconds()).unwrap().complete);
        assert!(matches!(
            graph.movement_route(&["runway".into(), "junction".into()], 5.0),
            Err(TopologyError::NoRoute(..))
        ));
    }
    #[test]
    fn rejects_invalid_or_ambiguous_topology() {
        let mut t = fixture();
        t.edges.push(edge("gate", "missing", false));
        assert!(matches!(
            GroundGraph::from_topology(&t),
            Err(TopologyError::UnknownNode(_))
        ));
        let mut t = fixture();
        t.nodes.push(t.nodes[0].clone());
        assert!(matches!(
            GroundGraph::from_topology(&t),
            Err(TopologyError::DuplicateNode(_))
        ));
        let mut t = fixture();
        t.edges.push(edge("junction", "gate", true));
        assert!(matches!(
            GroundGraph::from_topology(&t),
            Err(TopologyError::DuplicateEdge(..))
        ));
        let mut t = fixture();
        t.version = 2;
        assert!(matches!(
            GroundGraph::from_topology(&t),
            Err(TopologyError::UnsupportedVersion)
        ));
    }
    #[test]
    fn serde_roundtrip_preserves_provenance_and_inference() {
        let mut t = fixture();
        t.edges[0].inferred = true;
        let encoded = toml::to_string(&t).unwrap();
        let parsed: AirportTopology = toml::from_str(&encoded).unwrap();
        assert_eq!(parsed.provenance.source, "synthetic");
        assert!(parsed.edges[0].inferred);
        let graph = GroundGraph::from_topology(&parsed).unwrap();
        let path = graph.shortest_path("gate", "runway").unwrap();
        assert_eq!(path, ["gate", "junction", "runway"]);
        assert_eq!(
            graph.inferred_legs(&path).unwrap(),
            [("gate".into(), "junction".into())]
        );
    }
}
