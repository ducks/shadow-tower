//! Airport-specific inputs live at this boundary; movement consumes resolved data.
use crate::domain::{Airport, Runway};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Radio {
    pub airport: String,
    pub facility: String,
    pub runway: String,
    pub stand: String,
    pub hold_point: String,
    pub departure_route: String,
    pub exit: String,
    pub arrival_route: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub version: u32,
    pub id: String,
    pub airport: String,
    pub pavement: Option<String>,
    pub context: Option<String>,
    pub departure_taxi: String,
    pub traced_taxi: Option<String>,
    pub circuit: String,
    pub arrival_taxi: String,
    pub runway_geometry: String,
    pub radio: Radio,
    pub callsign: String,
    pub elevation_m: f64,
    pub touchdown_fraction: f64,
    pub rollout_stop_fraction: f64,
    pub touchdown_speed_mps: f64,
}

#[derive(Clone)]
pub struct Package {
    pub manifest: Manifest,
    pub airport: Airport,
    pub runway: Runway,
    pub departure_taxi: serde_json::Value,
    pub traced_taxi: Option<serde_json::Value>,
    pub circuit: shadow_tower::air_route::AirRouteSpec,
    pub arrival_taxi: crate::arrival_taxi::Plan,
    pub bundled: bool,
}
impl Package {
    pub fn from_env() -> anyhow::Result<Self> {
        match std::env::var_os("SHADOW_SCENARIO") {
            Some(path) => Self::load(Path::new(&path)),
            None => Self::bundled(),
        }
    }
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let root = path.parent().unwrap_or(Path::new("."));
        Self::resolve(
            &std::fs::read_to_string(path)?,
            |name| std::fs::read_to_string(root.join(name)).map_err(Into::into),
            false,
        )
    }
    pub fn bundled() -> anyhow::Result<Self> {
        Self::resolve(
            include_str!("../config/kpdx-scenario.json"),
            |name| {
                Ok(match name {
                    "kpdx.toml" => include_str!("../config/kpdx.toml"),
                    "kpdx-pavement.geojson" => include_str!("../config/kpdx-pavement.geojson"),
                    "kpdx-context.geojson" => include_str!("../config/kpdx-context.geojson"),
                    "kpdx-c12-departure.json" => include_str!("../config/kpdx-c12-departure.json"),
                    "kpdx-taxi-trace.json" => include_str!("../config/kpdx-taxi-trace.json"),
                    "kpdx-local-circuit.json" => include_str!("../config/kpdx-local-circuit.json"),
                    "kpdx-arrival-taxi.json" => include_str!("../config/kpdx-arrival-taxi.json"),
                    _ => anyhow::bail!("unknown bundled asset {name}"),
                }
                .into())
            },
            true,
        )
    }
    fn resolve(
        text: &str,
        read: impl Fn(&str) -> anyhow::Result<String>,
        bundled: bool,
    ) -> anyhow::Result<Self> {
        let manifest: Manifest = serde_json::from_str(text)?;
        anyhow::ensure!(manifest.version == 1, "unsupported scenario version");
        for value in [
            &manifest.id,
            &manifest.callsign,
            &manifest.radio.airport,
            &manifest.radio.facility,
            &manifest.radio.runway,
            &manifest.radio.stand,
            &manifest.radio.hold_point,
            &manifest.radio.departure_route,
            &manifest.radio.exit,
            &manifest.radio.arrival_route,
        ] {
            anyhow::ensure!(
                !value.trim().is_empty()
                    && value.len() <= 200
                    && !value.chars().any(char::is_control),
                "invalid scenario identifier/radio field"
            );
        }
        anyhow::ensure!(
            manifest.elevation_m.is_finite()
                && manifest.touchdown_fraction > 0.0
                && manifest.touchdown_fraction < manifest.rollout_stop_fraction
                && manifest.rollout_stop_fraction < 1.0
                && manifest.touchdown_speed_mps.is_finite()
                && manifest.touchdown_speed_mps > 0.0,
            "invalid landing parameters"
        );
        let mut airport: Airport = toml::from_str(&read(&manifest.airport)?)?;
        anyhow::ensure!(
            airport.icao == manifest.radio.airport,
            "scenario airport mismatch"
        );
        for runway in &mut airport.runways {
            runway.elevation_m = manifest.elevation_m;
        }
        validate_airport(&airport)?;
        let runway = airport
            .runways
            .iter()
            .find(|r| r.name == manifest.runway_geometry)
            .ok_or_else(|| anyhow::anyhow!("selected runway geometry not found"))?
            .clone();
        anyhow::ensure!(
            runway.name.split('/').next().map(str::trim) == Some(manifest.radio.runway.as_str()),
            "runway designation must match the oriented geometry's first end"
        );
        let json = |name: &str| -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::from_str(&read(name)?)?)
        };
        airport.pavement = manifest.pavement.as_deref().map(&json).transpose()?;
        airport.context = manifest.context.as_deref().map(&json).transpose()?;
        let departure_taxi = json(&manifest.departure_taxi)?;
        anyhow::ensure!(
            departure_taxi["route_id"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty()),
            "departure route requires an identifier"
        );
        let traced_taxi = manifest.traced_taxi.as_deref().map(&json).transpose()?;
        crate::departure::TaxiPlan::from_bundle(
            &departure_taxi.to_string(),
            &airport.icao,
            manifest.elevation_m,
        )?;
        if let Some(trace) = &traced_taxi {
            crate::departure::TaxiPlan::from_bundle(
                &trace.to_string(),
                &airport.icao,
                manifest.elevation_m,
            )?;
        }
        airport.taxi_trace = Some(departure_taxi.clone());
        let circuit: shadow_tower::air_route::AirRouteSpec =
            serde_json::from_str(&read(&manifest.circuit)?)?;
        circuit.validate()?;
        let mut arrival_taxi: crate::arrival_taxi::Plan =
            serde_json::from_str(&read(&manifest.arrival_taxi)?)?;
        arrival_taxi.elevation_m = manifest.elevation_m;
        arrival_taxi.validate()?;
        anyhow::ensure!(
            arrival_taxi.runway == manifest.radio.runway
                && arrival_taxi.stand == manifest.radio.stand,
            "arrival runway/stand mismatch"
        );
        let points = |key: &str| -> anyhow::Result<Vec<shadow_tower::ground::Position>> {
            Ok(serde_json::from_value(
                departure_taxi[key]["waypoints"].clone(),
            )?)
        };
        let pushback = points("pushback")?;
        let lineup = points("lineup")?;
        anyhow::ensure!(
            arrival_taxi.taxi.waypoints.last() == pushback.first(),
            "arrival does not return to departure stand"
        );
        let end = lineup
            .last()
            .ok_or_else(|| anyhow::anyhow!("empty lineup"))?;
        let dx = runway.b_lon - runway.a_lon;
        let dy = runway.b_lat - runway.a_lat;
        let fraction = ((end.longitude_deg - runway.a_lon) * dx
            + (end.latitude_deg - runway.a_lat) * dy)
            / (dx * dx + dy * dy);
        anyhow::ensure!(
            (0.0..1.0).contains(&fraction)
                && near(
                    end.latitude_deg,
                    end.longitude_deg,
                    runway.a_lat + dy * fraction,
                    runway.a_lon + dx * fraction
                ),
            "lineup does not join selected runway"
        );
        let mut origin = runway.clone();
        origin.a_lat = end.latitude_deg;
        origin.a_lon = end.longitude_deg;
        let departure_end = crate::departure::frame(&origin, crate::departure::FINISH_SECONDS);
        anyhow::ensure!(
            circuit.airport_id == airport.icao,
            "circuit airport mismatch"
        );
        let circuit_start = circuit.sample(0.0)?;
        anyhow::ensure!(
            near(
                circuit_start.latitude_deg,
                circuit_start.longitude_deg,
                departure_end.observation.latitude,
                departure_end.observation.longitude
            ) && (circuit_start.altitude_m_msl - departure_end.observation.altitude_m.unwrap())
                .abs()
                < 1.0,
            "circuit does not join departure endpoint"
        );
        let exit = arrival_taxi.exit.waypoints[0];
        let dx = runway.b_lon - runway.a_lon;
        let dy = runway.b_lat - runway.a_lat;
        let fraction = ((exit.longitude_deg - runway.a_lon) * dx
            + (exit.latitude_deg - runway.a_lat) * dy)
            / (dx * dx + dy * dy);
        anyhow::ensure!(
            fraction > manifest.touchdown_fraction
                && fraction < 1.0
                && near(
                    exit.latitude_deg,
                    exit.longitude_deg,
                    runway.a_lat + dy * fraction,
                    runway.a_lon + dx * fraction
                ),
            "arrival exit must begin on selected runway after touchdown"
        );
        Ok(Self {
            manifest,
            airport,
            runway,
            departure_taxi,
            traced_taxi,
            circuit,
            arrival_taxi,
            bundled,
        })
    }
    pub fn identify(&self, frame: &mut crate::departure::Frame) {
        frame.observation.callsign = self.manifest.callsign.clone();
    }
}
fn near(lat: f64, lon: f64, other_lat: f64, other_lon: f64) -> bool {
    ((lat - other_lat) * 111195.0).hypot((lon - other_lon) * 111195.0 * lat.to_radians().cos())
        < 2.0
}
pub fn validate_airport(airport: &Airport) -> anyhow::Result<()> {
    let point = |lat: f64, lon: f64| {
        lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
    };
    anyhow::ensure!(
        !airport.icao.is_empty()
            && point(airport.latitude, airport.longitude)
            && airport.radius_km.is_finite()
            && airport.radius_km > 0.0
            && !airport.runways.is_empty(),
        "invalid airport"
    );
    let mut names = std::collections::HashSet::new();
    for r in &airport.runways {
        anyhow::ensure!(
            names.insert(&r.name)
                && !r.name.is_empty()
                && point(r.a_lat, r.a_lon)
                && point(r.b_lat, r.b_lon)
                && (r.a_lat != r.b_lat || r.a_lon != r.b_lon)
                && r.elevation_m.is_finite()
                && r.heading_true.is_finite()
                && (0.0..360.0).contains(&r.heading_true),
            "invalid or duplicate runway"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternate_package_selects_named_runway_and_rejects_broken_connections() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/alternate-airport/scenario.json");
        let p = Package::load(&path).unwrap();
        assert_eq!(p.runway.name, "16 / 34");
        assert_ne!(p.runway.name, p.airport.runways[0].name);
        assert_eq!(p.arrival_taxi.elevation_m, 250.0);
        assert_eq!(p.manifest.radio.stand, "B7");
        let original = std::fs::read_to_string(&path).unwrap();
        for (field, value) in [
            ("runway_geometry", serde_json::json!("missing")),
            ("elevation_m", serde_json::json!(500)),
            ("version", serde_json::json!(99)),
        ] {
            let mut manifest: serde_json::Value = serde_json::from_str(&original).unwrap();
            manifest[field] = value;
            assert!(Package::resolve(
                &manifest.to_string(),
                |name| Ok(std::fs::read_to_string(path.parent().unwrap().join(name))?),
                false
            )
            .is_err());
        }
        for broken in ["departure.json", "circuit.json", "arrival.json"] {
            assert!(
                Package::resolve(
                    &original,
                    |name| {
                        let text = std::fs::read_to_string(path.parent().unwrap().join(name))?;
                        if name != broken {
                            return Ok(text);
                        }
                        let mut value: serde_json::Value = serde_json::from_str(&text)?;
                        match name {
                            "departure.json" => value["airport_id"] = serde_json::json!("WRONG"),
                            "circuit.json" => {
                                value["waypoints"][0]["latitude_deg"] = serde_json::json!(0)
                            }
                            _ => value["stand"] = serde_json::json!("WRONG"),
                        }
                        Ok(value.to_string())
                    },
                    false
                )
                .is_err(),
                "{broken} should be rejected"
            );
        }
    }
}
