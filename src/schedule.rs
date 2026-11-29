//! Optional AeroDataBox RapidAPI airport schedule source.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Flight {
    pub number: String,
    pub callsign: Option<String>,
    pub direction: String,
    pub other_airport: Option<String>,
    pub scheduled_local: Option<String>,
    pub status: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Board {
    pub flights: Vec<Flight>,
    pub updated_at: Option<u64>,
    pub status: String,
}
pub struct Schedule {
    client: reqwest::Client,
    endpoint: String,
    key: String,
}
impl Schedule {
    pub fn from_env(airport: &str) -> anyhow::Result<Option<Self>> {
        let key = match std::env::var("SHADOW_AERODATABOX_KEY") {
            Ok(v) if !v.is_empty() => v,
            _ => return Ok(None),
        };
        let endpoint = std::env::var("SHADOW_SCHEDULE_ENDPOINT").unwrap_or_else(|_| {
            format!("https://aerodatabox.p.rapidapi.com/flights/airports/icao/{airport}")
        });
        let url = reqwest::Url::parse(&endpoint)?;
        anyhow::ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
            "invalid schedule endpoint"
        );
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "invalid schedule endpoint"
        );
        Ok(Some(Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(25))
                .build()?,
            endpoint,
            key,
        }))
    }
    pub async fn fetch(&self, now: u64) -> anyhow::Result<Board> {
        let mut response = self
            .client
            .get(&self.endpoint)
            .query(&[("offsetMinutes", "-120"), ("durationMinutes", "720")])
            .header("X-RapidAPI-Key", &self.key)
            .header("X-RapidAPI-Host", "aerodatabox.p.rapidapi.com")
            .send()
            .await?
            .error_for_status()?;
        anyhow::ensure!(
            response.content_length().unwrap_or(0) <= 2_000_000,
            "schedule response too large"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            anyhow::ensure!(
                bytes.len() + chunk.len() <= 2_000_000,
                "schedule response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        let body: Value = serde_json::from_slice(&bytes)?;
        parse(&body, now)
    }
}
fn field(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 100 && !s.chars().any(char::is_control))
        .map(str::to_owned)
}
pub fn parse(body: &Value, now: u64) -> anyhow::Result<Board> {
    anyhow::ensure!(
        body.is_object() && (body.get("arrivals").is_some() || body.get("departures").is_some()),
        "invalid schedule response"
    );
    let mut flights = Vec::new();
    for (key, direction) in [("arrivals", "arrival"), ("departures", "departure")] {
        let Some(items) = body[key].as_array() else {
            continue;
        };
        for item in items.iter().take(40) {
            let Some(number) = field(&item["number"]) else {
                continue;
            };
            let movement = item
                .get("movement")
                .filter(|v| v.is_object())
                .or_else(|| {
                    item.get(if direction == "arrival" {
                        "arrival"
                    } else {
                        "departure"
                    })
                })
                .unwrap_or(&Value::Null);
            let opposite = if item.get("movement").is_some_and(Value::is_object) {
                &movement["airport"]
            } else if direction == "arrival" {
                &item["departure"]["airport"]
            } else {
                &item["arrival"]["airport"]
            };
            let callsign = field(&item["callSign"])
                .filter(|v| v.len() <= 12 && v.bytes().all(|b| b.is_ascii_alphanumeric()));
            flights.push(Flight {
                number,
                callsign,
                direction: direction.into(),
                other_airport: field(&opposite["iata"]).or_else(|| field(&opposite["icao"])),
                scheduled_local: field(&movement["scheduledTime"]["local"]),
                status: field(&item["status"]),
            });
        }
    }
    Ok(Board {
        flights,
        updated_at: Some(now),
        status: "AeroDataBox schedule · matches unverified".into(),
    })
}
pub fn unique_match<'a>(board: &'a Board, callsign: &str) -> Option<&'a Flight> {
    let mut found = board.flights.iter().filter(|f| {
        f.callsign
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(callsign))
    });
    let first = found.next()?;
    if found.next().is_some() {
        None
    } else {
        Some(first)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_unique_callsigns_are_matched() {
        let b=parse(&json!({"arrivals":[{"number":"AB1","callSign":"ABC1","movement":{"airport":{"iata":"SEA"}}},{"number":"CD2","callSign":"DUP"}],"departures":[{"number":"EF3","callSign":"DUP"}]}),1).unwrap();
        assert_eq!(
            unique_match(&b, "abc1").unwrap().other_airport.as_deref(),
            Some("SEA")
        );
        assert!(unique_match(&b, "DUP").is_none());
        assert!(unique_match(&b, "AB1").is_none());
    }
}
