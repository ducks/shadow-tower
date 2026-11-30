use crate::domain::{Aircraft, Transmission};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone)]
pub struct Model {
    client: reqwest::Client,
    endpoint: String,
    model: String,
    key: Option<String>,
    max_tokens: u32,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    speak: bool,
    callsign: String,
    text: String,
    #[serde(default)]
    heading: Option<u16>,
    #[serde(default)]
    altitude_ft: Option<u16>,
    #[serde(default)]
    takeoff_clearance: bool,
    #[serde(default)]
    acknowledged: bool,
}
#[derive(Clone, Copy, Debug)]
pub enum AgentMode {
    Shadow,
    Simulation,
    Departure,
}
#[derive(Clone, Copy, Debug)]
pub enum Instruction {
    Heading(u16),
    Altitude(u16),
    Takeoff,
}
pub struct AgentContext<'a> {
    pub airport: &'a str,
    pub flight_plan: Option<&'a crate::flight_plan::FlightPlan>,
    pub recent: &'a [Transmission],
    pub pilot: Option<&'a crate::world::PilotIdentity>,
    pub runway_occupancy: Option<&'a str>,
}
impl Model {
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let endpoint = match std::env::var("SHADOW_LLM_ENDPOINT") {
            Ok(v) if !v.is_empty() => v,
            _ => return Ok(None),
        };
        let url = reqwest::Url::parse(&endpoint)?;
        anyhow::ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
            "LLM endpoint must use HTTPS or loopback HTTP"
        );
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "invalid endpoint"
        );
        let model = std::env::var("SHADOW_LLM_MODEL")?;
        anyhow::ensure!(!model.trim().is_empty(), "model is empty");
        let max_tokens: u32 = std::env::var("SHADOW_LLM_MAX_TOKENS")
            .unwrap_or_else(|_| "1024".into())
            .parse()?;
        anyhow::ensure!(
            (128..=4096).contains(&max_tokens),
            "SHADOW_LLM_MAX_TOKENS must be 128–4096"
        );
        Ok(Some(Self {
            max_tokens,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(45))
                .build()?,
            endpoint,
            model,
            key: std::env::var("SHADOW_LLM_KEY").ok(),
        }))
    }
    pub async fn speak(
        &self,
        aircraft: &Aircraft,
        traffic: &[Aircraft],
        context: AgentContext<'_>,
        previous: Option<&str>,
        pilot: bool,
        mode: AgentMode,
    ) -> anyhow::Result<Option<(String, String, Option<Instruction>)>> {
        let instruction = if pilot && matches!(mode, AgentMode::Departure) {
            include_str!("../prompts/departure-pilot.txt")
        } else if pilot {
            include_str!("../prompts/pilot.txt")
        } else if matches!(mode, AgentMode::Simulation) {
            include_str!("../prompts/simulation-controller.txt")
        } else if matches!(mode, AgentMode::Departure) {
            include_str!("../prompts/departure-controller.txt")
        } else {
            include_str!("../prompts/controller.txt")
        };
        let input = json!({"airport":context.airport,"flight_plan":context.flight_plan.map(plan_context),"aircraft":if pilot { Some(aircraft_context(aircraft)) } else { None },"traffic":if pilot { vec![] } else { traffic.iter().map(aircraft_context).collect::<Vec<_>>() },"recent_simulated_transmissions":context.recent,"pilot_identity":if pilot { context.pilot } else { None },"runway_occupancy":context.runway_occupancy,"event":if matches!(mode, AgentMode::Departure) { "Takeoff clearance required" } else { "Periodic traffic assessment" },"controller_transmission":previous});
        let reply = self.complete(instruction, input).await?;
        if matches!(mode, AgentMode::Departure)
            && context.flight_plan.is_some_and(|p| p.circuit_enabled)
            && reply.speak
        {
            anyhow::ensure!(
                reply.text.to_ascii_lowercase().contains("circuit"),
                "circuit clearance/readback omitted the configured route"
            );
        }
        if pilot {
            anyhow::ensure!(
                reply.heading.is_none() && reply.altitude_ft.is_none() && !reply.takeoff_clearance,
                "pilot returned an instruction"
            );
            if matches!(mode, AgentMode::Departure) {
                anyhow::ensure!(
                    reply.acknowledged
                        && reply
                            .text
                            .to_ascii_lowercase()
                            .contains("cleared for takeoff"),
                    "invalid takeoff acknowledgement"
                );
            } else {
                anyhow::ensure!(!reply.acknowledged, "unexpected acknowledgement field");
            }
            Ok(validate(&reply, &aircraft.observation.callsign)?
                .map(|text| (reply.callsign, text, None)))
        } else if !reply.speak {
            anyhow::ensure!(
                reply.callsign.is_empty()
                    && reply.text.is_empty()
                    && reply.heading.is_none()
                    && reply.altitude_ft.is_none()
                    && !reply.takeoff_clearance
                    && !reply.acknowledged,
                "silent response contains speech"
            );
            Ok(None)
        } else {
            let target = traffic
                .iter()
                .find(|a| {
                    a.observation.callsign_reported && a.observation.callsign == reply.callsign
                })
                .ok_or_else(|| anyhow::anyhow!("controller selected an unknown callsign"))?;
            anyhow::ensure!(
                !reply.acknowledged,
                "controller cannot acknowledge for pilot"
            );
            let action = if matches!(mode, AgentMode::Departure) {
                anyhow::ensure!(
                    reply.takeoff_clearance
                        && reply.heading.is_none()
                        && reply.altitude_ft.is_none()
                        && reply
                            .text
                            .to_ascii_lowercase()
                            .contains("cleared for takeoff")
                        && target.observation.on_ground == Some(true)
                        && !target.takeoff_cleared,
                    "invalid takeoff clearance"
                );
                Some(Instruction::Takeoff)
            } else if matches!(mode, AgentMode::Simulation) {
                anyhow::ensure!(!reply.takeoff_clearance, "takeoff clearance not available");
                let number_is_spoken = |value: u16| {
                    reply
                        .text
                        .split(|c: char| !c.is_ascii_digit())
                        .any(|token| token == value.to_string())
                };
                match (reply.heading, reply.altitude_ft) {
                    (Some(h), None) if (1..=360).contains(&h) && number_is_spoken(h) => {
                        Some(Instruction::Heading(h))
                    }
                    (None, Some(a))
                        if (1000..=18000).contains(&a) && a % 100 == 0 && number_is_spoken(a) =>
                    {
                        Some(Instruction::Altitude(a))
                    }
                    _ => anyhow::bail!("invalid or inconsistent simulated instruction"),
                }
            } else {
                anyhow::ensure!(
                    reply.heading.is_none()
                        && reply.altitude_ft.is_none()
                        && !reply.takeoff_clearance,
                    "actions only supported in simulation"
                );
                None
            };
            Ok(validate(&reply, &target.observation.callsign)?
                .map(|text| (reply.callsign, text, action)))
        }
    }
    pub async fn cockpit_speak(
        &self,
        aircraft: &Aircraft,
        pilot: &crate::world::PilotIdentity,
        recent_radio: &[Transmission],
        recent_cockpit: &[crate::domain::CockpitTransmission],
    ) -> anyhow::Result<Option<String>> {
        let input = json!({"aircraft":aircraft_context(aircraft),"pilot_identity":pilot,"event":"initial climb","recent_radio":recent_radio,"recent_cockpit":recent_cockpit});
        let reply = self
            .complete(include_str!("../prompts/cockpit-pilot.txt"), input)
            .await?;
        anyhow::ensure!(
            reply.heading.is_none()
                && reply.altitude_ft.is_none()
                && !reply.takeoff_clearance
                && !reply.acknowledged,
            "cockpit reply contains an action"
        );
        validate_cockpit(&reply, &aircraft.observation.callsign)
    }
    pub async fn clearance_reply(
        &self,
        decision: &crate::clearance::Decision,
        aircraft: &Aircraft,
        flight_plan: Option<&crate::flight_plan::FlightPlan>,
        pilot: bool,
    ) -> anyhow::Result<crate::clearance::Reply> {
        let arrival = decision.action == crate::clearance::Action::TaxiIn;
        let landing = decision.action == crate::clearance::Action::Land;
        let scope = if arrival {
            "Only the assigned runway exit and arrival taxi route in the flight plan. Runway remains occupied until the configured exit release marker. No runway crossings or new runway entry."
        } else if landing {
            "Only the pinned approach and rollout on the flight plan runway are available. Landing clearance reserves the runway. Stops on the runway; no taxi or runway exit permission."
        } else {
            "Only the pinned simulated route is available. Taxi must stop at the assigned hold point short of the flight plan runway. No runway-entry permission."
        };
        let prompt = if arrival {
            include_str!("../prompts/arrival-taxi-controller.txt")
        } else if landing {
            include_str!("../prompts/landing-controller.txt")
        } else {
            include_str!("../prompts/ground-controller.txt")
        };
        let input = json!({"flight_plan":flight_plan.map(plan_context),"decision":decision,"aircraft":aircraft_context(aircraft),"role":if pilot {"pilot_readback"} else if landing {"tower_controller"} else {"ground_controller"},"assigned_instruction":decision.instruction(&aircraft.observation.callsign),"scope":scope,"response_fields":{"decision_id":decision.id,"flight_id":decision.flight_id,"route_id":decision.route_id,"callsign":aircraft.observation.callsign,"action":decision.action,"choice":if pilot {"readback or unable"} else {"approve or hold"},"reason":"brief reason"}});
        let reply = serde_json::from_value(self.complete_json(prompt, input).await?)?;
        Ok(reply)
    }
    async fn complete(&self, instruction: &str, input: Value) -> anyhow::Result<Reply> {
        Ok(serde_json::from_value(
            self.complete_json(instruction, input).await?,
        )?)
    }
    async fn complete_json(&self, instruction: &str, input: Value) -> anyhow::Result<Value> {
        let mut request=self.client.post(&self.endpoint).json(&json!({"model":self.model,"temperature":0.7,"max_tokens":self.max_tokens,"messages":[{"role":"system","content":instruction},{"role":"user","content":input.to_string()}]}));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let mut response = request.send().await?.error_for_status()?;
        anyhow::ensure!(
            response.content_length().unwrap_or(0) <= 65536,
            "model response too large"
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            anyhow::ensure!(
                bytes.len().saturating_add(chunk.len()) <= 65536,
                "model response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        let body: Value = serde_json::from_slice(&bytes)?;
        parse_completion(&body)
    }
}

// This is an observation projection, never the authoritative movement plan.
// Keep identity, intent and permission boundaries; geometry stays in the engine.
fn plan_context(plan: &crate::flight_plan::FlightPlan) -> Value {
    json!({
        "context_version": 1,
        "id": plan.id, "revision": plan.revision, "flight_id": plan.flight_id,
        "callsign": plan.callsign, "scenario_id": plan.scenario_id,
        "departure_airport": plan.departure_airport,
        "destination_airport": plan.destination_airport,
        "departure_stand": plan.departure_stand,
        "planned_departure_runway": plan.planned_departure_runway,
        "ground_route_id": plan.ground_route_id,
        "intent": plan.intent, "execution_scope": plan.execution_scope,
        "scheduled_release_tick": plan.scheduled_release_tick,
        "seconds_per_tick": plan.seconds_per_tick, "source": plan.source,
        "radio": plan.radio, "circuit_enabled": plan.circuit_enabled,
        "airborne_route": plan.airborne_route.as_ref().map(|route| json!({
            "id": route.id, "airport_id": route.airport_id,
            "limitations": route.limitations,
            "waypoint_count": route.waypoints.len(),
            "permission": "Takeoff clearance includes this configured circuit only when circuit_enabled; landing requires separate clearance."
        })),
        "landing_plan": plan.landing_plan.as_ref().map(|landing| json!({
            "id": landing.id, "runway": landing.runway,
            "circuit_route_id": landing.circuit_route_id,
            "permission": "Separate clearance reserves the runway for approach and rollout; no exit or taxi permission."
        })),
        "arrival_taxi": plan.arrival_taxi.as_ref().map(|arrival| json!({
            "id": arrival.id, "runway": arrival.runway, "stand": arrival.stand,
            "exit": plan.radio.exit, "route": plan.radio.arrival_route,
            "permission": "Separate clearance required; runway occupied until the configured exit release marker; no runway crossings."
        })),
        "geometry_scope": "Pinned routes validated by the simulation engine. Detailed coordinates and source provenance omitted; this observation does not authorize route changes or validate aircraft clearance."
    })
}

fn aircraft_context(aircraft: &Aircraft) -> Value {
    json!({
        "observation": aircraft.observation,
        "inferred_phase": aircraft.inferred_phase,
        "schedule_match": aircraft.schedule_match,
        "assigned_heading_deg": aircraft.assigned_heading_deg,
        "assigned_altitude_ft": aircraft.assigned_altitude_ft,
        "takeoff_cleared": aircraft.takeoff_cleared,
        "flight_id": aircraft.flight_id
    })
}

fn parse_completion(body: &Value) -> anyhow::Result<Value> {
    anyhow::ensure!(
        body["choices"][0]["finish_reason"] != "length",
        "model response truncated; increase SHADOW_LLM_MAX_TOKENS (reasoning also uses this allowance)"
    );
    let content = body["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("model response missing content"))?;
    Ok(serde_json::from_str(content.trim())?)
}
fn validate_cockpit(reply: &Reply, callsign: &str) -> anyhow::Result<Option<String>> {
    anyhow::ensure!(reply.callsign == callsign, "cockpit reply changed callsign");
    if !reply.speak {
        anyhow::ensure!(
            reply.text.trim().is_empty(),
            "silent cockpit response contains speech"
        );
        return Ok(None);
    }
    let text = reply.text.trim();
    anyhow::ensure!(
        !text.is_empty()
            && text.len() <= 300
            && !text.chars().any(char::is_control)
            && !text.to_ascii_lowercase().contains("gear"),
        "invalid cockpit remark or unsupported gear claim"
    );
    Ok(Some(text.into()))
}
fn validate(reply: &Reply, callsign: &str) -> anyhow::Result<Option<String>> {
    anyhow::ensure!(reply.callsign == callsign, "model changed callsign");
    if !reply.speak {
        anyhow::ensure!(
            reply.text.trim().is_empty(),
            "silent response contains speech"
        );
        return Ok(None);
    }
    let text = reply.text.trim();
    anyhow::ensure!(
        !text.is_empty()
            && text.len() <= 300
            && !text.chars().any(char::is_control)
            && text.contains(callsign),
        "invalid transmission"
    );
    Ok(Some(text.into()))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_context_preserves_identity_and_permissions_without_dense_geometry() {
        let package = crate::airport_package::Package::bundled().unwrap();
        let timing = crate::flight_plan::DepartureTiming {
            ground_route: Some(package.departure_taxi.clone()),
            package,
            arrival_taxi_enabled: true,
            landing_enabled: true,
            circuit_enabled: true,
            seconds_per_tick: 15,
            release_tick: 5,
            ready_tick: u64::MAX,
        };
        let plan = crate::flight_plan::FlightPlan::build(
            "test-flight",
            "CASCADE21",
            &crate::departure::TrajectorySource::Scripted,
            &timing,
        )
        .unwrap();
        let full = serde_json::to_string(&plan).unwrap();
        let compact = plan_context(&plan);
        assert_eq!(compact["id"], plan.id);
        assert_eq!(compact["revision"], plan.revision);
        assert_eq!(compact["flight_id"], plan.flight_id);
        assert_eq!(compact["radio"], serde_json::to_value(&plan.radio).unwrap());
        assert_eq!(
            compact["ground_route_id"],
            plan.ground_route_id.clone().unwrap()
        );
        assert_eq!(
            compact["landing_plan"]["id"],
            plan.landing_plan.as_ref().unwrap().id
        );
        assert_eq!(
            compact["arrival_taxi"]["id"],
            plan.arrival_taxi.as_ref().unwrap().id
        );
        assert!(compact["arrival_taxi"]["permission"]
            .as_str()
            .unwrap()
            .contains("occupied"));
        assert!(compact["airborne_route"].get("waypoints").is_none());
        assert!(compact["arrival_taxi"].get("provenance").is_none());
        assert!(compact.to_string().len() < full.len() / 5);
        assert_eq!(serde_json::to_string(&plan).unwrap(), full);
    }
    #[test]
    fn truncated_model_responses_are_rejected_with_actionable_diagnostic() {
        for content in [Value::Null, json!("{\"choice\":\"approve\"}")] {
            let error = parse_completion(&json!({"choices":[{
                "finish_reason":"length", "message":{"content":content}
            }]}))
            .unwrap_err();
            assert!(error.to_string().contains("SHADOW_LLM_MAX_TOKENS"));
        }
        assert_eq!(
            parse_completion(&json!({"choices":[{
                "finish_reason":"stop", "message":{"content":"{\"choice\":\"approve\"}"}
            }]}))
            .unwrap(),
            json!({"choice":"approve"})
        );
    }
    #[test]
    fn cockpit_rejects_unmodelled_gear_claims() {
        let mut reply = Reply {
            speak: true,
            callsign: "ONE".into(),
            text: "Positive rate, gear up".into(),
            heading: None,
            altitude_ft: None,
            takeoff_clearance: false,
            acknowledged: false,
        };
        assert!(validate_cockpit(&reply, "ONE").is_err());
        reply.text = "Positive rate.".into();
        assert_eq!(
            validate_cockpit(&reply, "ONE").unwrap().as_deref(),
            Some("Positive rate.")
        );
    }
    #[test]
    fn rejects_wrong_callsign_and_empty_speech() {
        assert!(validate(
            &Reply {
                speak: true,
                callsign: "OTHER".into(),
                text: "OTHER hello".into(),
                heading: None,
                altitude_ft: None,
                takeoff_clearance: false,
                acknowledged: false
            },
            "ONE"
        )
        .is_err());
        assert!(validate(
            &Reply {
                speak: true,
                callsign: "ONE".into(),
                text: "".into(),
                heading: None,
                altitude_ft: None,
                takeoff_clearance: false,
                acknowledged: false
            },
            "ONE"
        )
        .is_err());
        assert!(validate(
            &Reply {
                speak: false,
                callsign: "ONE".into(),
                text: "".into(),
                heading: None,
                altitude_ft: None,
                takeoff_clearance: false,
                acknowledged: false
            },
            "ONE"
        )
        .unwrap()
        .is_none());
    }
}
