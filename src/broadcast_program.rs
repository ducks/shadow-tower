//! Wall-clock scheduling and last-good playback, independent of flight movement.
use crate::domain::Recording;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::AsyncWriteExt;

pub const ARCHIVE_NAME: &str = "broadcast-session.json";
const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Schedule {
    pub interval: u64,
    pub timeout: u64,
}
impl Schedule {
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let Some(interval) = std::env::var("SHADOW_BROADCAST_INTERVAL_SECONDS").ok() else {
            return Ok(None);
        };
        let interval = interval.parse()?;
        let timeout = std::env::var("SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS")
            .unwrap_or_else(|_| "900".into())
            .parse()?;
        anyhow::ensure!(
            (60..=86400).contains(&interval),
            "broadcast interval must be 60..=86400 seconds"
        );
        anyhow::ensure!(
            (15..=3600).contains(&timeout),
            "broadcast live timeout must be 15..=3600 seconds"
        );
        Ok(Some(Self { interval, timeout }))
    }
    /// UTC epoch-aligned slots. Never catch up by running missed flights in a burst.
    pub fn next_slot(self, now: u64) -> u64 {
        now.saturating_sub(now % self.interval)
            .saturating_add(self.interval)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct View {
    pub phase: String,
    pub interval_seconds: u64,
    pub recorded_at: Option<u64>,
    pub next_live_at: u64,
    pub last_error: Option<String>,
}

pub struct Program {
    pub schedule: Schedule,
    pub next_live_at: u64,
    pub live_started_at: Option<u64>,
    pub recorded_at: Option<u64>,
    pub last_error: Option<String>,
}
impl Program {
    pub fn new(schedule: Schedule, now: u64) -> Self {
        Self {
            schedule,
            next_live_at: schedule.next_slot(now),
            live_started_at: Some(now),
            recorded_at: None,
            last_error: None,
        }
    }
    pub fn due(&self, now: u64) -> bool {
        self.live_started_at.is_none() && now >= self.next_live_at
    }
    pub fn timed_out(&self, now: u64) -> bool {
        self.live_started_at
            .is_some_and(|start| now.saturating_sub(start) >= self.schedule.timeout)
    }
    pub fn start(&mut self, now: u64) {
        self.live_started_at = Some(now);
        self.next_live_at = self.schedule.next_slot(now);
        self.last_error = None;
    }
    pub fn finish(&mut self, now: u64, error: Option<String>) {
        self.live_started_at = None;
        self.next_live_at = self.schedule.next_slot(now);
        self.last_error = error;
    }
    pub fn view(&self) -> View {
        View {
            phase: if self.live_started_at.is_some() {
                "live"
            } else if self.recorded_at.is_some() {
                "replay"
            } else {
                "waiting"
            }
            .into(),
            interval_seconds: self.schedule.interval,
            recorded_at: self.recorded_at,
            next_live_at: self.next_live_at,
            last_error: self.last_error.clone(),
        }
    }
}

/// Used only until a completed archive becomes the authoritative schedule.
#[derive(Serialize, Deserialize)]
pub struct BootstrapSchedule {
    pub version: u32,
    pub airport: String,
    pub scenario_id: String,
    pub next_live_at: u64,
}
impl BootstrapSchedule {
    pub async fn load(data: &Path, airport: &str, scenario: &str) -> anyhow::Result<Option<Self>> {
        let path = data.join("broadcast-bootstrap.json");
        let metadata = match tokio::fs::metadata(&path).await {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        anyhow::ensure!(metadata.len() <= 4096, "bootstrap schedule too large");
        let bytes = tokio::fs::read(path).await?;
        anyhow::ensure!(bytes.len() <= 4096, "bootstrap schedule too large");
        let schedule: Self = serde_json::from_slice(&bytes)?;
        anyhow::ensure!(
            schedule.version == 1
                && schedule.airport == airport
                && schedule.scenario_id == scenario,
            "incompatible bootstrap schedule"
        );
        Ok(Some(schedule))
    }
    pub async fn save(&self, data: &Path) -> anyhow::Result<()> {
        let temp = data.join("broadcast-bootstrap.json.tmp");
        let mut file = tokio::fs::File::create(&temp).await?;
        file.write_all(&serde_json::to_vec(self)?).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(temp, data.join("broadcast-bootstrap.json")).await?;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Archive {
    pub version: u32,
    pub scenario_id: String,
    pub recorded_at: u64,
    pub next_live_at: u64,
    pub recording: Recording,
}
impl Archive {
    pub fn validate(&self, airport: &str, scenario: &str) -> anyhow::Result<()> {
        let r = &self.recording;
        anyhow::ensure!(
            self.version == 1 && r.version == 1,
            "unsupported broadcast archive version"
        );
        anyhow::ensure!(
            r.airport.icao == airport && self.scenario_id == scenario,
            "broadcast archive belongs to a different scenario"
        );
        crate::airport_package::validate_airport(&r.airport)?;
        anyhow::ensure!(
            !r.frames.is_empty() && r.frames.len() <= 3600,
            "invalid broadcast frame count"
        );
        let last = r.frames.last().unwrap();
        let id = last
            .flight_id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("recording has no flight identity"))?;
        anyhow::ensure!(last.departure_progress.as_ref().is_some_and(|p| p.parked_tick.is_some())
            && last.aircraft.iter().any(|a| a.inferred_phase == "parked" && a.observation.velocity_ms == Some(0.0)), "only completed parked flights can become a broadcast replay");
        anyhow::ensure!(
            r.frames.iter().all(|f| f.mode == "departure"
                && f.flight_id.as_deref() == Some(id)
                && f.flight_plan
                    .as_ref()
                    .is_some_and(|p| p.flight_id == id && p.scenario_id == scenario)),
            "mixed or incompatible broadcast frames"
        );
        Ok(())
    }
    pub async fn load(data: &Path, airport: &str, scenario: &str) -> anyhow::Result<Option<Self>> {
        let path = data.join(ARCHIVE_NAME);
        let metadata = match tokio::fs::metadata(&path).await {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        anyhow::ensure!(metadata.len() <= MAX_BYTES, "broadcast archive too large");
        let bytes = tokio::fs::read(path).await?;
        anyhow::ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "broadcast archive too large"
        );
        let archive: Self = serde_json::from_slice(&bytes)?;
        archive.validate(airport, scenario)?;
        Ok(Some(archive))
    }
    pub async fn save(&self, data: &Path) -> anyhow::Result<()> {
        self.validate(&self.recording.airport.icao, &self.scenario_id)?;
        let bytes = serde_json::to_vec(self)?;
        anyhow::ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "broadcast archive too large"
        );
        let temp = data.join("broadcast-session.json.tmp");
        let mut file = tokio::fs::File::create(&temp).await?;
        file.write_all(&bytes).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(temp, data.join(ARCHIVE_NAME)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configurable_slots_skip_missed_runs_and_do_not_overlap() {
        for interval in [60, 900, 3600, 86400] {
            let schedule = Schedule {
                interval,
                timeout: 30,
            };
            let mut p = Program::new(schedule, interval - 1);
            assert_eq!(p.next_live_at, interval);
            assert!(!p.due(interval * 3)); // Active flight must finish first.
            assert!(!p.timed_out(interval));
            assert!(p.timed_out(interval + 29));
            p.finish(interval * 3 + 1, None);
            assert_eq!(p.next_live_at, interval * 4);
            assert!(!p.due(interval * 4 - 1));
            assert!(p.due(interval * 4));
            p.start(interval * 4);
            assert!(!p.due(interval * 5));
        }
    }
}
