//! Offline adapter for OpenStreetMap Overpass JSON airport ground features.
//!
//! Only shared OSM node IDs create connections. Geometric intersections and
//! nearby gates are not connected automatically; callers must inspect gaps.
use crate::ground::Position;
use crate::topology::{AirportTopology, Edge, Node, NodeKind, Provenance};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Deserialize)]
struct Response {
    elements: Vec<Element>,
}
#[derive(Debug, Deserialize)]
struct Element {
    #[serde(rename = "type")]
    kind: String,
    id: u64,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    nodes: Vec<u64>,
    #[serde(default)]
    tags: BTreeMap<String, String>,
}

#[derive(Debug)]
pub enum ImportError {
    InvalidJson(serde_json::Error),
    MissingAirportId,
    MissingSourceVersion,
    MissingNode(u64),
    InvalidNode(u64),
    InvalidWay(u64),
    UnsupportedOneway { way: u64, value: String },
    NoFeatures,
}

/// Convert a saved Overpass response into a provider-independent topology.
/// `source_version` should identify the extract, such as its timestamp or hash.
/// Does not fetch data, infer junctions, or verify operational permissions.
pub fn import_overpass_json(
    input: &str,
    airport_id: &str,
    source_version: &str,
) -> Result<AirportTopology, ImportError> {
    if airport_id.trim().is_empty() {
        return Err(ImportError::MissingAirportId);
    }
    if source_version.trim().is_empty() {
        return Err(ImportError::MissingSourceVersion);
    }
    let response: Response = serde_json::from_str(input).map_err(ImportError::InvalidJson)?;
    let mut source_nodes = BTreeMap::new();
    let mut gates = BTreeSet::new();
    let mut ways = Vec::new();
    for element in response.elements {
        match element.kind.as_str() {
            "node" => {
                if matches!(
                    element.tags.get("aeroway").map(String::as_str),
                    Some("gate" | "parking_position")
                ) {
                    gates.insert(element.id);
                }
                source_nodes.insert(element.id, (element.lat, element.lon));
            }
            "way"
                if matches!(
                    element.tags.get("aeroway").map(String::as_str),
                    Some("taxiway" | "taxilane" | "runway")
                ) =>
            {
                ways.push(element)
            }
            _ => {}
        }
    }
    ways.sort_by_key(|way| way.id);
    let mut used = gates.clone();
    let mut runway_nodes = BTreeSet::new();
    let mut arcs = BTreeSet::new();
    for way in ways {
        if way.nodes.len() < 2 {
            return Err(ImportError::InvalidWay(way.id));
        }
        let direction = match way.tags.get("oneway").map(String::as_str) {
            None | Some("no" | "0" | "false") => 0,
            Some("yes" | "1" | "true") => 1,
            Some("-1") => -1,
            Some(other) => {
                return Err(ImportError::UnsupportedOneway {
                    way: way.id,
                    value: other.into(),
                })
            }
        };
        let is_runway = way.tags.get("aeroway").is_some_and(|v| v == "runway");
        for id in &way.nodes {
            used.insert(*id);
            if is_runway {
                runway_nodes.insert(*id);
            }
        }
        for pair in way.nodes.windows(2) {
            if pair[0] == pair[1] {
                return Err(ImportError::InvalidWay(way.id));
            }
            if direction >= 0 {
                arcs.insert((pair[0], pair[1]));
            }
            if direction <= 0 {
                arcs.insert((pair[1], pair[0]));
            }
        }
    }
    if used.is_empty() {
        return Err(ImportError::NoFeatures);
    }
    let mut nodes = Vec::new();
    for id in used {
        let (lat, lon) = source_nodes.get(&id).ok_or(ImportError::MissingNode(id))?;
        let (lat, lon) = (
            lat.ok_or(ImportError::InvalidNode(id))?,
            lon.ok_or(ImportError::InvalidNode(id))?,
        );
        if !lat.is_finite()
            || !lon.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lon)
        {
            return Err(ImportError::InvalidNode(id));
        }
        nodes.push(Node {
            id: format!("osm-node-{id}"),
            kind: if gates.contains(&id) {
                NodeKind::Gate
            } else if runway_nodes.contains(&id) {
                NodeKind::Runway
            } else {
                NodeKind::Taxiway
            },
            position: Position {
                latitude_deg: lat,
                longitude_deg: lon,
            },
        });
    }
    let edges = arcs
        .into_iter()
        .map(|(from, to)| Edge {
            from: format!("osm-node-{from}"),
            to: format!("osm-node-{to}"),
            one_way: true,
            inferred: false,
        })
        .collect();
    Ok(AirportTopology {
        version: 1,
        airport_id: airport_id.into(),
        provenance: Provenance { source: "OpenStreetMap contributors".into(), source_version: source_version.into(), transformation: "overpass-ground-v1".into(), limitations: vec!["Only shared node IDs create connections; nearby gates and geometric intersections are not inferred.".into(), "OSM coverage, operational restrictions, and one-way tags may be incomplete; runway segments are not clearance or permission to enter.".into()] },
        nodes, edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::topology::{GroundGraph, TopologyError};
    const SAMPLE: &str = r#"{"elements":[
      {"type":"node","id":1,"lat":45.0,"lon":-122.0,"tags":{"aeroway":"gate"}},
      {"type":"node","id":2,"lat":45.001,"lon":-122.0},
      {"type":"node","id":3,"lat":45.002,"lon":-122.0},
      {"type":"node","id":4,"lat":45.001,"lon":-122.001,"tags":{"aeroway":"gate"}},
      {"type":"way","id":10,"nodes":[1,2],"tags":{"aeroway":"taxilane"}},
      {"type":"way","id":11,"nodes":[2,3],"tags":{"aeroway":"taxiway","oneway":"yes"}},
      {"type":"way","id":12,"nodes":[1,2],"tags":{"aeroway":"taxilane"}}
    ]}"#;
    #[test]
    fn imports_shared_nodes_direction_and_disconnected_gates() {
        let topology = import_overpass_json(SAMPLE, "TEST", "2026-01-01").unwrap();
        assert_eq!(topology.provenance.source, "OpenStreetMap contributors");
        assert_eq!(topology.nodes.len(), 4);
        assert_eq!(topology.edges.len(), 3); // duplicate way is deduplicated
        let graph = GroundGraph::from_topology(&topology).unwrap();
        assert_eq!(graph.components().len(), 2);
        assert_eq!(
            graph.shortest_path("osm-node-1", "osm-node-3").unwrap(),
            ["osm-node-1", "osm-node-2", "osm-node-3"]
        );
        assert!(matches!(
            graph.shortest_path("osm-node-3", "osm-node-1"),
            Err(TopologyError::NoRoute(..))
        ));
        assert!(matches!(
            graph.shortest_path("osm-node-4", "osm-node-2"),
            Err(TopologyError::NoRoute(..))
        ));
    }
    #[test]
    fn rejects_missing_nodes_and_unknown_direction() {
        assert!(matches!(
            import_overpass_json(
                &SAMPLE.replace("\"id\":3,\"lat\"", "\"id\":30,\"lat\""),
                "TEST",
                "v1"
            ),
            Err(ImportError::MissingNode(3))
        ));
        assert!(matches!(
            import_overpass_json(
                &SAMPLE.replace("\"oneway\":\"yes\"", "\"oneway\":\"conditional\""),
                "TEST",
                "v1"
            ),
            Err(ImportError::UnsupportedOneway { .. })
        ));
    }
}
