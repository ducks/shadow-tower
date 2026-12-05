//! Published procedure knowledge. Never infer a flyable connection across legs.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub version: u8,
    pub airport_id: String,
    pub cycle: String,
    pub source_url: String,
    pub archive_sha256: String,
    pub data_sha256: String,
    pub effective_from: String,
    pub effective_until: String,
    pub limitations: String,
    pub charts: Vec<String>,
    pub notes: Vec<String>,
    pub branches: Vec<Branch>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub id: String,
    pub procedure: String,
    pub kind: String,
    pub route_type: String,
    pub transition: String,
    pub legs: Vec<Leg>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fix {
    pub id: String,
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub raw_record: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leg {
    pub sequence: u16,
    pub path_terminator: String,
    pub fix: Option<Fix>,
    pub waypoint_description: String,
    pub turn_direction: String,
    pub magnetic_course: String,
    pub distance_or_time: String,
    pub altitude_description: String,
    pub altitude_1: String,
    pub altitude_2: String,
    pub speed_limit: String,
    pub vertical_angle: String,
    pub raw_record: String,
    pub continuations: Vec<String>,
}
/// Reference intent is deliberately distinct from an executable flight plan.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub catalog: Catalog,
    pub flight_routes: BTreeMap<String, Intent>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub departure: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub departure_profile: Option<crate::procedure_flight::Profile>,
    pub approach: String,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Guidance<'a> {
    InitialFix { fix: &'a Fix },
    TrackToFix { fix: &'a Fix },
    RequiresImplementation { path_terminator: &'a str },
    MissedApproachRequiresClearance,
    EndOfBranch,
}
impl Branch {
    /// Returns the current instruction, never skipping an unsupported leg.
    /// Lateral guidance only: raw vertical/speed restrictions remain on the leg.
    pub fn guidance(&self, index: usize) -> Guidance<'_> {
        let Some(leg) = self.legs.get(index) else {
            return Guidance::EndOfBranch;
        };
        if self.legs[..=index]
            .iter()
            .any(|l| l.waypoint_description.as_bytes().get(2) == Some(&b'M'))
        {
            return Guidance::MissedApproachRequiresClearance;
        }
        match (leg.path_terminator.as_str(), leg.fix.as_ref()) {
            ("IF", Some(fix)) => Guidance::InitialFix { fix },
            ("TF", Some(fix)) => Guidance::TrackToFix { fix },
            _ => Guidance::RequiresImplementation {
                path_terminator: &leg.path_terminator,
            },
        }
    }
}
impl Catalog {
    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        let catalog: Self = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        catalog.validate()?;
        Ok(catalog)
    }
    pub fn branch(&self, id: &str) -> anyhow::Result<&Branch> {
        self.branches
            .iter()
            .find(|b| b.id == id)
            .ok_or_else(|| anyhow::anyhow!("unknown procedure branch {id}"))
    }
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == 1 && !self.airport_id.is_empty(),
            "invalid procedure catalog"
        );
        anyhow::ensure!(
            self.cycle.len() == 4 && self.cycle.bytes().all(|c| c.is_ascii_digit()),
            "invalid cycle"
        );
        for hash in [&self.archive_sha256, &self.data_sha256] {
            anyhow::ensure!(
                hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid source digest"
            );
        }
        let mut ids = BTreeSet::new();
        anyhow::ensure!(
            !self.branches.is_empty() && self.branches.len() <= 1000,
            "invalid branch count"
        );
        for branch in &self.branches {
            anyhow::ensure!(
                ids.insert(&branch.id) && !branch.id.is_empty() && !branch.legs.is_empty(),
                "empty or duplicate branch"
            );
            let mut previous = None;
            for leg in &branch.legs {
                anyhow::ensure!(
                    previous.is_none_or(|n| leg.sequence > n),
                    "unordered procedure legs"
                );
                previous = Some(leg.sequence);
                anyhow::ensure!(
                    leg.path_terminator.len() == 2
                        && leg.path_terminator.bytes().all(|c| c.is_ascii_uppercase()),
                    "invalid path terminator"
                );
                for raw in std::iter::once(&leg.raw_record).chain(&leg.continuations) {
                    anyhow::ensure!(
                        raw.len() == 132 && raw.is_ascii(),
                        "invalid CIFP source record"
                    );
                }
                if let Some(fix) = &leg.fix {
                    anyhow::ensure!(
                        !fix.id.is_empty()
                            && fix.latitude_deg.is_finite()
                            && fix.longitude_deg.is_finite()
                            && fix.latitude_deg.abs() <= 90.
                            && fix.longitude_deg.abs() <= 180.,
                        "invalid fix"
                    );
                }
                if matches!(leg.path_terminator.as_str(), "IF" | "TF" | "CF" | "DF") {
                    anyhow::ensure!(leg.fix.is_some(), "fix-terminated leg missing fix");
                }
            }
        }
        Ok(())
    }
}
impl Context {
    pub fn load(path: &std::path::Path) -> anyhow::Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            catalog: String,
            flight_routes: BTreeMap<String, Intent>,
        }
        let input: Input = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        Ok(Self {
            catalog: Catalog::load(
                &path
                    .parent()
                    .unwrap_or(std::path::Path::new("."))
                    .join(input.catalog),
            )?,
            flight_routes: input.flight_routes,
        })
    }
    pub fn validate(
        &self,
        flights: &[crate::operations::FlightPlan],
        runway: &str,
    ) -> anyhow::Result<()> {
        self.catalog.validate()?;
        anyhow::ensure!(
            self.flight_routes.len() == flights.len(),
            "every flight needs route intent"
        );
        for flight in flights {
            let intent = self
                .flight_routes
                .get(&flight.id)
                .ok_or_else(|| anyhow::anyhow!("missing flight route"))?;
            if let Some(profile) = &intent.departure_profile {
                profile.validate()?;
                anyhow::ensure!(
                    flight.kind == crate::operations::FlightKind::Departure,
                    "executable profile requires departure lifecycle"
                );
            }
            let departure = self.catalog.branch(&intent.departure)?;
            if let Some(profile) = &intent.departure_profile {
                profile.validate_branch(departure)?;
            }
            let approach = self.catalog.branch(&intent.approach)?;
            anyhow::ensure!(
                departure.kind == "departure" && departure.transition == format!("RW{runway}"),
                "departure/runway mismatch"
            );
            anyhow::ensure!(
                approach.kind == "approach"
                    && approach.legs.iter().any(|l| l
                        .fix
                        .as_ref()
                        .is_some_and(|f| f.id == format!("RW{runway}"))),
                "approach/runway mismatch"
            );
        }
        Ok(())
    }
    pub fn departure_configured(&self, branch: &str) -> bool {
        self.flight_routes
            .values()
            .any(|r| r.departure == branch && r.departure_profile.is_some())
    }
    pub fn guidance_label(&self, branch: &Branch, index: usize) -> &'static str {
        if self.departure_configured(&branch.id) {
            match branch.legs[index].path_terminator.as_str() {
                "VI" => return "heading_to_intercept",
                "CF" => return "course_to_fix",
                _ => {}
            }
        }
        match branch.guidance(index) {
            Guidance::InitialFix { .. } => "initial_fix",
            Guidance::TrackToFix { .. } => "track_to_fix",
            Guidance::RequiresImplementation { .. } => "requires_implementation",
            Guidance::MissedApproachRequiresClearance => "missed_approach_requires_clearance",
            Guidance::EndOfBranch => "end_of_branch",
        }
    }
    /// Compact, provider-independent model context; raw records remain in catalog.
    pub fn observation(&self) -> serde_json::Value {
        let ids: BTreeSet<_> = self
            .flight_routes
            .values()
            .flat_map(|r| [&r.departure, &r.approach])
            .collect();
        serde_json::json!({
            "status":if self.flight_routes.values().any(|r|r.departure_profile.is_some()) {"departure_profiles_configured"} else {"reference_intent_only_not_executed"},
            "airport_id":self.catalog.airport_id,"cycle":self.catalog.cycle,
            "flight_routes":self.flight_routes,
            "limitations":self.catalog.limitations,"notes":self.catalog.notes,
            "branches":ids.into_iter().filter_map(|id| self.catalog.branch(id).ok()).map(|b| serde_json::json!({
                "id":b.id,"legs":b.legs.iter().enumerate().map(|(i,l)|serde_json::json!({
                    "sequence":l.sequence,"path_terminator":l.path_terminator,
                    "fix":l.fix.as_ref().map(|f|serde_json::json!({"id":f.id,"latitude_deg":f.latitude_deg,"longitude_deg":f.longitude_deg})),
                    "altitude_description":l.altitude_description,"altitude_1_ft_or_fl":l.altitude_1,
                    "altitude_2_ft_or_fl":l.altitude_2,"speed_limit_kt":l.speed_limit,
                    "magnetic_course_tenths_deg":l.magnetic_course,
                    "lateral_guidance":self.guidance_label(b,i)
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        })
    }
}
