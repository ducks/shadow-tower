//! Inspect a saved Overpass JSON extract without fetching anything.
//! Usage: cargo run --example inspect_osm -- FILE AIRPORT_ID SOURCE_VERSION
use shadow_tower::{osm::import_overpass_json, topology::GroundGraph};
use std::{env, fs};

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    anyhow::ensure!(
        args.len() == 3,
        "usage: inspect_osm FILE AIRPORT_ID SOURCE_VERSION"
    );
    let data = fs::read_to_string(&args[0])?;
    let topology = import_overpass_json(&data, &args[1], &args[2])
        .map_err(|e| anyhow::anyhow!("import failed: {e:?}"))?;
    let graph = GroundGraph::from_topology(&topology)
        .map_err(|e| anyhow::anyhow!("invalid topology: {e:?}"))?;
    let components = graph.components();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "airport_id": topology.airport_id,
            "source": topology.provenance,
            "nodes": topology.nodes.len(),
            "directed_edges": topology.edges.len(),
            "weak_components": components.len(),
            "isolated_nodes": components.iter().filter(|c| c.len() == 1).count(),
            "largest_component": components.iter().map(Vec::len).max().unwrap_or(0),
        }))?
    );
    Ok(())
}
