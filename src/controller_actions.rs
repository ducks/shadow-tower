//! Data-driven controller guidance, bound to implemented engine permissions.
//! Definitions describe choices; they never grant authority or bypass validation.
use crate::operations::{Action, Permission};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub version: u8,
    pub sources: BTreeMap<String, String>,
    pub actions: BTreeMap<String, Definition>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub availability: Availability,
    pub permission: Option<Permission>,
    pub purpose: String,
    pub use_when: String,
    pub inputs: Vec<String>,
    pub effect: String,
    pub constraints: Vec<String>,
    pub phraseology_template: Option<String>,
    pub source_refs: Vec<String>,
    pub missing_capability: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Implemented,
    Planned,
}
pub fn permission_id(permission: Permission) -> &'static str {
    match permission {
        Permission::Hold => "hold",
        Permission::Pushback => "pushback",
        Permission::TaxiOut => "taxi_out",
        Permission::Takeoff => "takeoff",
        Permission::Land => "land",
        Permission::TaxiIn => "taxi_in",
    }
}
impl Catalog {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(65_537)
            .read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() <= 65_536, "action catalog exceeds 64 KiB");
        let catalog: Self = serde_json::from_slice(&bytes)?;
        catalog.validate()?;
        Ok(catalog)
    }
    pub fn from_env() -> anyhow::Result<Self> {
        let path = std::env::var_os("SHADOW_ACTION_CATALOG")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| "config/controller/actions.json".into());
        Self::load(&path)
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == 1 && (6..=16).contains(&self.actions.len()),
            "invalid action catalog version or count"
        );
        for (id, definition) in &self.actions {
            anyhow::ensure!(
                !id.is_empty()
                    && id.len() <= 32
                    && id.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
                "invalid action id"
            );
            for text in [
                &definition.purpose,
                &definition.use_when,
                &definition.effect,
            ] {
                anyhow::ensure!(
                    !text.trim().is_empty() && text.len() <= 2048,
                    "missing or oversized action guidance for {id}"
                );
            }
            anyhow::ensure!(
                !definition.inputs.is_empty() && !definition.constraints.is_empty(),
                "missing action contract for {id}"
            );
            anyhow::ensure!(
                definition
                    .source_refs
                    .iter()
                    .all(|key| self.sources.contains_key(key)),
                "unknown source for {id}"
            );
            match definition.availability {
                Availability::Implemented => {
                    anyhow::ensure!(definition.inputs == ["flight_id"], "implemented action {id} accepts only flight_id; route and limits are engine-owned");
                    let permission = definition.permission.ok_or_else(|| anyhow::anyhow!("missing engine permission for {id}"))?;
                    anyhow::ensure!(id == permission_id(permission) && definition.missing_capability.is_none(), "invalid implemented binding for {id}");
                }
                Availability::Planned => anyhow::ensure!(definition.permission.is_none() && definition.missing_capability.as_ref().is_some_and(|s|!s.trim().is_empty()), "planned action {id} must have no engine binding and must explain its missing capability"),
            }
        }
        for permission in [
            Permission::Hold,
            Permission::Pushback,
            Permission::TaxiOut,
            Permission::Takeoff,
            Permission::Land,
            Permission::TaxiIn,
        ] {
            let id = permission_id(permission);
            anyhow::ensure!(
                self.actions
                    .get(id)
                    .is_some_and(|d| d.availability == Availability::Implemented
                        && d.permission == Some(permission)),
                "missing implemented action {id}"
            );
        }
        Ok(())
    }
    /// Only definitions for existing pending engine requests reach the model.
    /// A definition may describe a blocked request; assessments remain authoritative.
    pub fn for_requests(&self, requests: &[Action]) -> BTreeMap<&'static str, &Definition> {
        requests
            .iter()
            .filter_map(|request| match request {
                Action::Clear { permission, .. } => {
                    let id = permission_id(*permission);
                    Some((id, &self.actions[id]))
                }
                Action::Advance => None,
            })
            .collect()
    }
}
