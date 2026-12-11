//! Inspect sourced routes without a model call or a running server.
use shadow_tower::procedures::Catalog;
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(
        (1..=2).contains(&args.len()),
        "usage: airport_routes CATALOG.json [BRANCH_ID]"
    );
    let catalog = Catalog::load(std::path::Path::new(&args[0]))?;
    let value = if let Some(id) = args.get(1) {
        let branch = catalog.branch(id)?;
        serde_json::json!({"airport":catalog.airport_id,"cycle":catalog.cycle,"branch":branch,"guidance":(0..branch.legs.len()).map(|i|branch.guidance(i)).collect::<Vec<_>>()})
    } else {
        serde_json::json!({"airport":catalog.airport_id,"cycle":catalog.cycle,"branches":catalog.branches.iter().map(|b|&b.id).collect::<Vec<_>>()})
    };
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
