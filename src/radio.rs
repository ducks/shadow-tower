use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

#[derive(Clone)]
enum Provider {
    Piper {
        executable: PathBuf,
        controller: PathBuf,
        pilot: PathBuf,
    },
    OpenRouter {
        client: reqwest::Client,
        endpoint: String,
        key: String,
        model: String,
        controller: String,
        pilot: String,
    },
}

#[derive(Clone)]
pub struct Speech {
    provider: Provider,
    audio_dir: PathBuf,
    effects: bool,
}
impl Speech {
    pub fn from_env(audio_dir: &Path) -> anyhow::Result<Option<Self>> {
        let selected = std::env::var("SHADOW_TTS_PROVIDER").unwrap_or_else(|_| "piper".into());
        let provider = match selected.as_str() {
            "none" => return Ok(None),
            "piper" => {
                let (Some(executable), Some(controller), Some(pilot)) = (
                    std::env::var_os("SHADOW_PIPER_BIN"),
                    std::env::var_os("SHADOW_PIPER_CONTROLLER_MODEL"),
                    std::env::var_os("SHADOW_PIPER_PILOT_MODEL"),
                ) else {
                    return Ok(None);
                };
                Provider::Piper {
                    executable: executable.into(),
                    controller: controller.into(),
                    pilot: pilot.into(),
                }
            }
            "openrouter" => {
                let endpoint = std::env::var("SHADOW_TTS_ENDPOINT")
                    .unwrap_or_else(|_| "https://openrouter.ai/api/v1/audio/speech".into());
                let url = reqwest::Url::parse(&endpoint)?;
                // Override is only for local development and tests: never send the key to arbitrary hosts.
                anyhow::ensure!(
                    (url.scheme() == "https"
                        && url.host_str() == Some("openrouter.ai")
                        && url.port().is_none())
                        || (url.scheme() == "http"
                            && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
                    "TTS endpoint must be OpenRouter HTTPS or loopback HTTP"
                );
                anyhow::ensure!(
                    url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none(),
                    "invalid TTS endpoint"
                );
                let required = |name| -> anyhow::Result<String> {
                    let value = std::env::var(name)?;
                    anyhow::ensure!(!value.trim().is_empty(), "{name} is empty");
                    Ok(value)
                };
                Provider::OpenRouter {
                    client: reqwest::Client::builder()
                        .timeout(Duration::from_secs(45))
                        .redirect(reqwest::redirect::Policy::none())
                        .build()?,
                    endpoint,
                    key: required("SHADOW_TTS_KEY")?,
                    model: required("SHADOW_TTS_MODEL")?,
                    controller: required("SHADOW_TTS_CONTROLLER_VOICE")?,
                    pilot: required("SHADOW_TTS_PILOT_VOICE")?,
                }
            }
            _ => anyhow::bail!("SHADOW_TTS_PROVIDER must be piper, openrouter, or none"),
        };
        Ok(Some(Self {
            provider,
            audio_dir: audio_dir.into(),
            effects: std::env::var("SHADOW_RADIO_FX").as_deref() == Ok("1"),
        }))
    }
    pub async fn synthesize(
        &self,
        id: &str,
        text: &str,
        pilot: bool,
        radio_effects: bool,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(uuid::Uuid::parse_str(id).is_ok(), "invalid audio id");
        tokio::fs::create_dir_all(&self.audio_dir).await?;
        let extension = match &self.provider {
            Provider::Piper { .. } => "wav",
            Provider::OpenRouter { .. } => "mp3",
        };
        let output = self.audio_dir.join(format!("{id}.{extension}"));
        match &self.provider {
            Provider::Piper {
                executable,
                controller,
                pilot: pilot_voice,
            } => {
                let voice = if pilot { pilot_voice } else { controller };
                let mut child = Command::new(executable)
                    .arg("--model")
                    .arg(voice)
                    .arg("--output_file")
                    .arg(&output)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn()?;
                let mut stdin = child
                    .stdin
                    .take()
                    .ok_or_else(|| anyhow::anyhow!("speech stdin unavailable"))?;
                stdin.write_all(text.as_bytes()).await?;
                stdin.shutdown().await?;
                drop(stdin);
                let result = tokio::time::timeout(Duration::from_secs(45), child.wait()).await??;
                anyhow::ensure!(result.success(), "speech engine failed");
            }
            Provider::OpenRouter {
                client,
                endpoint,
                key,
                model,
                controller,
                pilot: pilot_voice,
            } => {
                let voice = if pilot { pilot_voice } else { controller };
                let mut response = client.post(endpoint).bearer_auth(key).json(&serde_json::json!({"model":model,"input":text,"voice":voice,"response_format":"mp3"})).send().await?.error_for_status()?;
                let mime = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim();
                anyhow::ensure!(
                    mime.eq_ignore_ascii_case("audio/mpeg"),
                    "speech response is not audio/mpeg"
                );
                anyhow::ensure!(
                    response.content_length().unwrap_or(0) <= 20 * 1024 * 1024,
                    "speech response too large"
                );
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await? {
                    anyhow::ensure!(
                        bytes.len().saturating_add(chunk.len()) <= 20 * 1024 * 1024,
                        "speech response too large"
                    );
                    bytes.extend_from_slice(&chunk);
                }
                anyhow::ensure!(
                    bytes.len() > 4
                        && (bytes.starts_with(b"ID3")
                            || (bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0)),
                    "speech response is not MP3"
                );
                tokio::fs::write(&output, bytes).await?;
            }
        }
        if self.effects && radio_effects {
            let filtered = self.audio_dir.join(format!("{id}.filtered.{extension}"));
            let mut ffmpeg = Command::new("ffmpeg")
                .args(["-nostdin", "-v", "error", "-y", "-i"])
                .arg(&output)
                .args([
                    "-af",
                    "highpass=f=300,lowpass=f=3000,acompressor=threshold=0.125:ratio=3",
                ])
                .arg(&filtered)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()?;
            let status = tokio::time::timeout(Duration::from_secs(45), ffmpeg.wait()).await??;
            anyhow::ensure!(status.success(), "radio effects failed");
            tokio::fs::rename(filtered, &output).await?;
        }
        let size = tokio::fs::metadata(&output).await?.len();
        anyhow::ensure!(
            size > 44 && size <= 20 * 1024 * 1024,
            "invalid speech audio size"
        );
        if extension == "wav" {
            let mut file = tokio::fs::File::open(&output).await?;
            let mut header = [0u8; 12];
            file.read_exact(&mut header).await?;
            anyhow::ensure!(
                &header[..4] == b"RIFF" && &header[8..] == b"WAVE",
                "speech engine did not output WAV"
            );
        }
        Ok(format!("/audio/{id}.{extension}"))
    }
}
