use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Runway {
    pub name: String,
    pub a_lat: f64,
    pub a_lon: f64,
    pub b_lat: f64,
    pub b_lon: f64,
    pub heading_true: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Airport {
    pub icao: String,
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    pub radius_km: f64,
    pub runways: Vec<Runway>,
    /// Optional display geometry, retained with recordings. Older sessions omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pavement: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taxi_trace: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Observation {
    pub icao24: String,
    pub callsign: String,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude_m: Option<f64>,
    pub heading_deg: Option<f64>,
    pub velocity_ms: Option<f64>,
    pub vertical_rate_ms: Option<f64>,
    pub on_ground: Option<bool>,
    pub callsign_reported: bool,
    pub observed_at: u64,
    pub source: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Aircraft {
    pub observation: Observation,
    pub inferred_phase: String,
    pub trail: Vec<(f64, f64)>,
    #[serde(default)]
    pub schedule_match: Option<crate::schedule::Flight>,
    #[serde(default)]
    pub assigned_heading_deg: Option<u16>,
    #[serde(default)]
    pub assigned_altitude_ft: Option<u16>,
    #[serde(default)]
    pub takeoff_cleared: bool,
    #[serde(default)]
    pub flight_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Transmission {
    pub id: String,
    pub speaker: String,
    pub callsign: String,
    pub text: String,
    pub audio_url: Option<String>,
    pub audio_status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CockpitTransmission {
    pub id: String,
    pub flight_id: String,
    pub pilot_id: String,
    pub callsign: String,
    pub event: String,
    pub text: String,
    pub audio_url: Option<String>,
    pub audio_status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departure_progress: Option<crate::flight_plan::Progress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flight_plan: Option<crate::flight_plan::FlightPlan>,
    #[serde(default)]
    pub openap_available: bool,
    /// Simulated departure trajectory provenance, absent in older recordings.
    #[serde(default)]
    pub trajectory: Option<crate::departure::TrajectorySource>,
    #[serde(default)]
    pub cockpit_transmissions: Vec<CockpitTransmission>,
    #[serde(default)]
    pub runway_occupancy: Option<String>,
    #[serde(default)]
    pub flight_id: Option<String>,
    pub tick: u64,
    pub aircraft: Vec<Aircraft>,
    pub transmissions: Vec<Transmission>,
    pub mode: String,
    pub status: String,
    #[serde(default)]
    pub playing: bool,
    #[serde(default)]
    pub generation: u64,
    #[serde(default)]
    pub schedule: crate::schedule::Board,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recording {
    pub version: u32,
    pub airport: Airport,
    pub frames: Vec<Snapshot>,
}

pub fn kpdx() -> anyhow::Result<Airport> {
    let mut airport: Airport = toml::from_str(include_str!("../config/kpdx.toml"))?;
    airport.pavement = Some(serde_json::from_str(include_str!(
        "../config/kpdx-pavement.geojson"
    ))?);
    airport.taxi_trace = Some(serde_json::from_str(include_str!(
        "../config/kpdx-taxi-trace.json"
    ))?);
    airport.context = Some(serde_json::from_str(include_str!(
        "../config/kpdx-context.geojson"
    ))?);
    Ok(airport)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pavement_survives_recording_and_old_airports_still_load() {
        let airport = kpdx().unwrap();
        let features = airport.pavement.as_ref().unwrap()["features"]
            .as_array()
            .unwrap();
        assert_eq!(
            features
                .iter()
                .filter(|f| f["geometry"]["type"] == "Polygon")
                .count(),
            3
        );
        assert_eq!(
            features
                .iter()
                .filter(|f| f["geometry"]["type"] == "LineString")
                .count(),
            2
        );
        let recording = Recording {
            version: 1,
            airport,
            frames: vec![],
        };
        let restored: Recording =
            serde_json::from_str(&serde_json::to_string(&recording).unwrap()).unwrap();
        assert_eq!(restored.airport.pavement, recording.airport.pavement);
        assert_eq!(restored.airport.context, recording.airport.context);
        let old: Airport = toml::from_str(include_str!("../config/kpdx.toml")).unwrap();
        assert!(old.pavement.is_none());
        assert!(old.context.is_none());
    }
}
