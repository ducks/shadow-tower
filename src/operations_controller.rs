//! Bounded provider transport shared by the operations CLI and live map.
use serde_json::{json, Value};
use std::time::Duration;
#[derive(Clone)]
pub struct Controller {
    client: reqwest::Client,
    endpoint: String,
    key: Option<String>,
    instruction: &'static str,
    pub model: String,
    pub max_tokens: u32,
}
impl Controller {
    pub fn from_env() -> anyhow::Result<Self> {
        let endpoint = std::env::var("SHADOW_LLM_ENDPOINT")?;
        let url = reqwest::Url::parse(&endpoint)?;
        anyhow::ensure!(
            url.scheme() == "https"
                || (url.scheme() == "http"
                    && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
            "endpoint requires HTTPS or loopback HTTP"
        );
        anyhow::ensure!(
            url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "endpoint cannot contain credentials, query or fragment"
        );
        let model = std::env::var("SHADOW_LLM_MODEL")?;
        let max_tokens = std::env::var("SHADOW_LLM_MAX_TOKENS")
            .unwrap_or_else(|_| "1024".into())
            .parse()?;
        anyhow::ensure!(
            !model.trim().is_empty() && (128..=4096).contains(&max_tokens),
            "invalid model or token limit"
        );
        Ok(Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(45))
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            instruction: crate::operations_benchmark::INSTRUCTION,
            endpoint,
            key: std::env::var("SHADOW_LLM_KEY").ok(),
            model,
            max_tokens,
        })
    }
    pub fn with_instruction(mut self, instruction: &'static str) -> Self {
        self.instruction = instruction;
        self
    }
    /// Return the bounded provider body, including non-success HTTP status, for
    /// audit. Never include credentials or echo provider errors into UI status.
    pub async fn complete(&self, observation: Value) -> anyhow::Result<Value> {
        let mut request=self.client.post(&self.endpoint).json(&json!({"model":self.model,"temperature":0,"max_tokens":self.max_tokens,"response_format":{"type":"json_object"},"messages":[{"role":"system","content":self.instruction},{"role":"user","content":observation.to_string()}]}));
        if let Some(key) = &self.key {
            request = request.bearer_auth(key);
        }
        let mut response = request.send().await?;
        if !response.status().is_success() {
            return Ok(json!({"http_status":response.status().as_u16()}));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            anyhow::ensure!(
                bytes.len().saturating_add(chunk.len()) <= 262144,
                "provider response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
    pub fn reply(body: &Value) -> anyhow::Result<String> {
        anyhow::ensure!(
            body["choices"][0]["finish_reason"] == "stop",
            "provider did not finish normally"
        );
        Ok(body["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing response content"))?
            .into())
    }
}
