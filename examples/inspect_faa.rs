//! Inspect a saved FAA AM_Taxiway GeoJSON extract.
//! Usage: cargo run --example inspect_faa -- FILE AIRPORT_ID EXTRACT_VERSION
use shadow_tower::faa::{import_taxiways, OperationalStatus};
use std::{env, fs};

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    anyhow::ensure!(
        args.len() == 3,
        "usage: inspect_faa FILE AIRPORT_ID EXTRACT_VERSION"
    );
    let input = fs::read_to_string(&args[0])?;
    let data = import_taxiways(&input, &args[1], &args[2])
        .map_err(|e| anyhow::anyhow!("FAA import failed: {e:?}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "airport_id": data.airport_id,
            "source": data.source,
            "source_version": data.source_version,
            "features": data.features.len(),
            "open": data.features.iter().filter(|f| f.operational_status == OperationalStatus::Open).count(),
            "closed": data.features.iter().filter(|f| f.operational_status == OperationalStatus::Closed).count(),
            "limitations": data.limitations,
        }))?
    );
    Ok(())
}
