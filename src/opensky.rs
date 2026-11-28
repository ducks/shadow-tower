//! OpenSky REST adapter. Observations are read-only facts; missing positions are skipped.
use crate::domain::Observation;
use serde_json::Value;
use std::time::{Duration, Instant};
#[derive(Debug)]
pub struct RateLimit(pub u64);
impl std::fmt::Display for RateLimit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OpenSky rate limited")
    }
}
impl std::error::Error for RateLimit {}

fn bounds(airport: &crate::domain::Airport) -> [(&'static str, f64); 4] {
    let lat_delta = airport.radius_km / 111.0;
    let south = (airport.latitude - lat_delta).max(-90.0);
    let north = (airport.latitude + lat_delta).min(90.0);
    let lon_delta = (lat_delta
        / south
            .abs()
            .max(north.abs())
            .to_radians()
            .cos()
            .max(0.000001))
    .min(180.0);
    let west = airport.longitude - lon_delta;
    let east = airport.longitude + lon_delta;
    let (west, east) = if west < -180.0 || east > 180.0 {
        (-180.0, 180.0)
    } else {
        (west, east)
    };
    [
        ("lamin", south),
        ("lomin", west),
        ("lamax", north),
        ("lomax", east),
    ]
}
pub struct OpenSky {
    bounds: [(&'static str, f64); 4],
    client: reqwest::Client,
    credentials: Option<(String, String)>,
    token: Option<(String, Instant)>,
    endpoint: String,
}
impl OpenSky {
    pub fn from_env(airport: &crate::domain::Airport) -> anyhow::Result<Self> {
        let credentials = match (
            std::env::var("SHADOW_OPENSKY_CLIENT_ID"),
            std::env::var("SHADOW_OPENSKY_CLIENT_SECRET"),
        ) {
            (Ok(id), Ok(secret)) if !id.is_empty() && !secret.is_empty() => Some((id, secret)),
            (Err(_), Err(_)) => None,
            _ => anyhow::bail!("both OpenSky client ID and secret are required"),
        };
        let endpoint = std::env::var("SHADOW_OPENSKY_ENDPOINT")
            .unwrap_or_else(|_| "https://opensky-network.org/api/states/all".into());
        let url = reqwest::Url::parse(&endpoint)?;
        anyhow::ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))),
            "invalid OpenSky endpoint"
        );
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "invalid OpenSky endpoint"
        );
        Ok(Self {
            bounds: bounds(airport),
            endpoint,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(25))
                .build()?,
            credentials,
            token: None,
        })
    }
    pub fn poll_seconds(&self) -> u64 {
        let default = if self.credentials.is_some() { 30 } else { 300 };
        std::env::var("SHADOW_POLL_SECONDS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(default)
            .clamp(15, 3600)
    }
    async fn access_token(&mut self) -> anyhow::Result<Option<String>> {
        let Some((id, secret)) = &self.credentials else {
            return Ok(None);
        };
        if let Some((token, expires)) = &self.token {
            if Instant::now() < *expires {
                return Ok(Some(token.clone()));
            }
        }
        let response=self.client.post("https://auth.opensky-network.org/auth/realms/opensky-network/protocol/openid-connect/token")
            .form(&[("grant_type","client_credentials"),("client_id",id.as_str()),("client_secret",secret.as_str())]).send().await?.error_for_status()?;
        let body: Value = response.json().await?;
        let token = body["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow::anyhow!("OpenSky token missing"))?
            .to_owned();
        let lifetime = body["expires_in"].as_u64().unwrap_or(1800).clamp(60, 3600);
        self.token = Some((
            token.clone(),
            Instant::now() + Duration::from_secs(lifetime - 30),
        ));
        Ok(Some(token))
    }
    pub async fn fetch(&mut self, now: u64) -> anyhow::Result<Vec<Observation>> {
        let token = self.access_token().await?;
        let mut req = self.client.get(&self.endpoint).query(&self.bounds);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        let mut response = req.send().await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            self.token = None;
            anyhow::bail!("OpenSky authentication failed; token will refresh on next poll");
        }
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry = response
                .headers()
                .get("x-rate-limit-retry-after-seconds")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(3600)
                .clamp(30, 86400);
            return Err(RateLimit(retry).into());
        }
        response = response.error_for_status()?;
        anyhow::ensure!(
            response.content_length().unwrap_or(0) <= 2_000_000,
            "OpenSky response too large"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            anyhow::ensure!(
                bytes.len() + chunk.len() <= 2_000_000,
                "OpenSky response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        let body: Value = serde_json::from_slice(&bytes)?;
        normalize(&body, now)
    }
}
pub fn normalize(body: &Value, now: u64) -> anyhow::Result<Vec<Observation>> {
    let states = match body
        .get("states")
        .ok_or_else(|| anyhow::anyhow!("OpenSky states missing"))?
    {
        Value::Null => return Ok(vec![]),
        Value::Array(v) => v,
        _ => anyhow::bail!("invalid OpenSky states"),
    };
    let mut result = Vec::new();
    for row in states.iter().take(200) {
        let Some(v) = row.as_array() else { continue };
        if v.len() < 12 {
            continue;
        }
        let Some(id) = v[0]
            .as_str()
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        let Some(timestamp) = v[3]
            .as_u64()
            .filter(|t| *t <= now.saturating_add(5) && now.saturating_sub(*t) <= 900)
        else {
            continue;
        };
        let (Some(lon), Some(lat)) = (v[5].as_f64(), v[6].as_f64()) else {
            continue;
        };
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            continue;
        }
        let callsign = v[1].as_str().map(str::trim).filter(|s| {
            !s.is_empty() && s.len() <= 12 && s.bytes().all(|c| c.is_ascii_alphanumeric())
        });
        result.push(Observation {
            icao24: id.to_ascii_lowercase(),
            callsign: callsign.unwrap_or(id).to_owned(),
            callsign_reported: callsign.is_some(),
            latitude: lat,
            longitude: lon,
            altitude_m: v[7].as_f64(),
            on_ground: v[8].as_bool(),
            velocity_ms: v[9].as_f64().filter(|v| *v >= 0.0),
            vertical_rate_ms: v[11].as_f64(),
            heading_deg: v[10].as_f64().filter(|v| (0.0..360.0).contains(v)),
            observed_at: timestamp,
            source: "opensky".into(),
        });
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn normalizes_missing_and_invalid_fields() {
        let body = json!({"states":[["abc123","  TEST7  ","US",100,100,-122.5,45.5,null,false,null,null,null],["ffffff",null,"US",null,100,-122.5,45.5,1,false,1,1,1],["bad",null,"US",100,100,-122.5,45.5,1,false,1,1,1]]});
        let v = normalize(&body, 100).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].callsign, "TEST7");
        assert_eq!(v[0].altitude_m, None);
        assert_eq!(v[0].heading_deg, None);
    }
}
