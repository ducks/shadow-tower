mod agents;
mod airport_package;
mod arrival_taxi;
mod broadcast_program;
mod circuit;
mod clearance;
mod departure;
mod domain;
mod flight_plan;
mod kernel;
mod landing;
mod live_operations;
mod mapped_operations;
mod mapped_surface;
mod mapped_view;
mod opensky;
mod operations_view;
mod radio;
mod scenario;
mod schedule;
mod server;
mod simulation;
mod store;
mod traffic;
mod world;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let addr = std::env::var("SHADOW_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let addr: std::net::SocketAddr = addr.parse()?;
    anyhow::ensure!(
        addr.ip().is_loopback() || std::env::var("SHADOW_ALLOW_REMOTE").as_deref() == Ok("1"),
        "non-loopback listening requires SHADOW_ALLOW_REMOTE=1; configure network access controls"
    );
    if let Some(path) = std::env::var_os("SHADOW_MAP_EXPORT") {
        let geometry = mapped_view::geometry()?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        serde_json::to_writer_pretty(file, &geometry.scenario)?;
        return Ok(());
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let router = if std::env::var("SHADOW_TELEMETRY").as_deref() == Ok("operations-live") {
        live_operations::router()?
    } else if std::env::var("SHADOW_TELEMETRY").as_deref() == Ok("operations-map") {
        mapped_view::router()?
    } else if std::env::var("SHADOW_TELEMETRY").as_deref() == Ok("operations") {
        operations_view::router()?
    } else {
        let data = std::env::var_os("SHADOW_DATA_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "data".into());
        let app = server::App::new(airport_package::Package::from_env()?, data).await?;
        server::router(app)
    };
    println!(
        "Shadow Tower: http://{} · simulated, not for aviation",
        listener.local_addr()?
    );
    axum::serve(listener, router).await?;
    Ok(())
}
