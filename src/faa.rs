//! Import saved FAA airport-diagram GeoJSON taxiway surfaces.
//!
//! Pavement polygons are not a taxiway centerline graph. This adapter preserves
//! surfaces and status; it does not infer routes, gates, or airport coverage.
use crate::ground::Position;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationalStatus {
    Open,
    Closed,
    Unknown,
    Other(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaxiwaySurface {
    pub object_id: u64,
    pub faa_id: Option<String>,
    pub icao_id: Option<String>,
    pub designator: Option<String>,
    pub surface_code: Option<String>,
    pub operational_status: OperationalStatus,
    /// Polygon -> ring -> position. Inner rings represent holes.
    pub polygons: Vec<Vec<Vec<Position>>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TaxiwaySurfaces {
    pub version: u32,
    pub airport_id: String,
    pub source: String,
    pub source_version: String,
    pub limitations: Vec<String>,
    pub features: Vec<TaxiwaySurface>,
}

#[derive(Debug)]
pub enum FaaError {
    InvalidJson(serde_json::Error),
    InvalidCollection,
    ServiceError,
    PartialResponse,
    UnsupportedCrs,
    MissingAirportId,
    MissingSourceVersion,
    NoFeatures,
    InvalidFeature(usize),
    WrongAirport(usize),
    UnsupportedGeometry(usize),
    InvalidPolygon(usize),
}

/// Import one saved FAA GeoJSON taxiway layer for one airport. The caller must
/// identify its data cycle/extract and ensure all query pages were retrieved.
pub fn import_taxiways(
    input: &str,
    airport_id: &str,
    source_version: &str,
) -> Result<TaxiwaySurfaces, FaaError> {
    if airport_id.trim().is_empty() {
        return Err(FaaError::MissingAirportId);
    }
    if source_version.trim().is_empty() {
        return Err(FaaError::MissingSourceVersion);
    }
    let value: Value = serde_json::from_str(input).map_err(FaaError::InvalidJson)?;
    if value.get("error").is_some() {
        return Err(FaaError::ServiceError);
    }
    if value.get("exceededTransferLimit").and_then(Value::as_bool) == Some(true) {
        return Err(FaaError::PartialResponse);
    }
    if value.get("type").and_then(Value::as_str) != Some("FeatureCollection") {
        return Err(FaaError::InvalidCollection);
    }
    if let Some(crs) = value.get("crs") {
        if crs.pointer("/properties/name").and_then(Value::as_str) != Some("EPSG:4326") {
            return Err(FaaError::UnsupportedCrs);
        }
    }
    let features = value
        .get("features")
        .and_then(Value::as_array)
        .ok_or(FaaError::InvalidCollection)?;
    if features.is_empty() {
        return Err(FaaError::NoFeatures);
    }
    let mut result = Vec::new();
    for (index, feature) in features.iter().enumerate() {
        if feature.get("type").and_then(Value::as_str) != Some("Feature") {
            return Err(FaaError::InvalidFeature(index));
        }
        let props = feature
            .get("properties")
            .and_then(Value::as_object)
            .ok_or(FaaError::InvalidFeature(index))?;
        let get_string = |key: &str| props.get(key).and_then(Value::as_str).map(str::to_owned);
        let object_id = props
            .get("OBJECTID")
            .and_then(Value::as_u64)
            .ok_or(FaaError::InvalidFeature(index))?;
        let faa_id = get_string("FAA_ID");
        let icao_id = get_string("ICAO_ID");
        if !faa_id
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(airport_id))
            && !icao_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(airport_id))
        {
            return Err(FaaError::WrongAirport(index));
        }
        let status = match get_string("TWY_OPER").as_deref() {
            Some("2") => OperationalStatus::Open,
            Some("7") => OperationalStatus::Closed,
            None | Some("5") => OperationalStatus::Unknown,
            Some(code) => OperationalStatus::Other(code.to_owned()),
        };
        let geometry = feature
            .get("geometry")
            .ok_or(FaaError::InvalidFeature(index))?;
        let coordinates = geometry
            .get("coordinates")
            .ok_or(FaaError::InvalidFeature(index))?
            .clone();
        let raw: Vec<Vec<Vec<Vec<f64>>>> =
            match geometry.get("type").and_then(Value::as_str) {
                Some("Polygon") => vec![serde_json::from_value(coordinates)
                    .map_err(|_| FaaError::InvalidPolygon(index))?],
                Some("MultiPolygon") => serde_json::from_value(coordinates)
                    .map_err(|_| FaaError::InvalidPolygon(index))?,
                _ => return Err(FaaError::UnsupportedGeometry(index)),
            };
        if raw.is_empty() {
            return Err(FaaError::InvalidPolygon(index));
        }
        let mut polygons = Vec::new();
        for polygon in raw {
            if polygon.is_empty() {
                return Err(FaaError::InvalidPolygon(index));
            }
            let mut rings = Vec::new();
            for ring in polygon {
                if ring.len() < 4 || ring.first() != ring.last() {
                    return Err(FaaError::InvalidPolygon(index));
                }
                let mut points = Vec::new();
                for coordinate in ring {
                    if coordinate.len() != 2 {
                        return Err(FaaError::InvalidPolygon(index));
                    }
                    let (lon, lat) = (coordinate[0], coordinate[1]);
                    if !lat.is_finite()
                        || !lon.is_finite()
                        || !(-90.0..=90.0).contains(&lat)
                        || !(-180.0..=180.0).contains(&lon)
                    {
                        return Err(FaaError::InvalidPolygon(index));
                    }
                    points.push(Position {
                        latitude_deg: lat,
                        longitude_deg: lon,
                    });
                }
                rings.push(points);
            }
            polygons.push(rings);
        }
        result.push(TaxiwaySurface {
            object_id,
            faa_id,
            icao_id,
            designator: get_string("DESIGNATOR"),
            surface_code: get_string("SURFACE"),
            operational_status: status,
            polygons,
        });
    }
    Ok(TaxiwaySurfaces { version: 1, airport_id: airport_id.into(), source: "FAA Aeronautical Information Services, AM_Taxiway".into(), source_version: source_version.into(), limitations: vec!["Pavement polygons are not centerlines, an airport routing graph, or clearance to enter.".into(), "The caller must verify extract completeness, source cycle, and airport coverage.".into()], features: result })
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r#"{"type":"FeatureCollection","crs":{"type":"name","properties":{"name":"EPSG:4326"}},"features":[{"type":"Feature","properties":{"OBJECTID":1,"FAA_ID":"MEM","ICAO_ID":"KMEM","DESIGNATOR":"A","TWY_OPER":"2","SURFACE":"1"},"geometry":{"type":"Polygon","coordinates":[[[-90.0,35.0],[-90.0,35.1],[-89.9,35.1],[-90.0,35.0]]]}}]}"#;
    #[test]
    fn imports_longitude_latitude_and_status() {
        let data = import_taxiways(SAMPLE, "KMEM", "test-cycle").unwrap();
        assert_eq!(data.features[0].operational_status, OperationalStatus::Open);
        assert_eq!(
            data.features[0].polygons[0][0][0],
            Position {
                longitude_deg: -90.0,
                latitude_deg: 35.0
            }
        );
        assert_eq!(data.features[0].designator.as_deref(), Some("A"));
    }
    #[test]
    fn rejects_empty_wrong_airport_partial_and_bad_geometry() {
        assert!(matches!(
            import_taxiways(SAMPLE, "KPDX", "v"),
            Err(FaaError::WrongAirport(0))
        ));
        assert!(matches!(
            import_taxiways(r#"{"type":"FeatureCollection","features":[]}"#, "KPDX", "v"),
            Err(FaaError::NoFeatures)
        ));
        assert!(matches!(
            import_taxiways(
                &SAMPLE.replace(
                    "\"features\":",
                    "\"exceededTransferLimit\":true,\"features\":"
                ),
                "KMEM",
                "v"
            ),
            Err(FaaError::PartialResponse)
        ));
        assert!(matches!(
            import_taxiways(
                &SAMPLE.replace("[-90.0,35.0]]]", "[-89.0,35.0]]]"),
                "KMEM",
                "v"
            ),
            Err(FaaError::InvalidPolygon(0))
        ));
    }
}
