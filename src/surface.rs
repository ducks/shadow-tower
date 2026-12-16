//! Deterministic section occupancy, independent of controllers and wall clocks.
//!
//! Routes are ordered, contiguous distance intervals supplied by an airport
//! adapter. Shared physical sections (including junctions) must share an ID in
//! every route, regardless of travel direction. This module does not infer
//! geometric intersections or prove that a route follows the airport graph.
use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dimensions {
    pub length_m: f64,
    pub wingspan_m: f64,
}

impl Dimensions {
    /// Use exact OpenAP aircraft properties; missing dimensions are an error.
    pub fn from_openap(aircraft: &openap_rs::Aircraft) -> Result<Self> {
        let dimensions = Self {
            length_m: aircraft
                .fuselage
                .as_ref()
                .and_then(|f| f.length)
                .ok_or_else(|| anyhow::anyhow!("OpenAP aircraft has no fuselage length"))?,
            wingspan_m: aircraft
                .wing
                .as_ref()
                .and_then(|w| w.span)
                .ok_or_else(|| anyhow::anyhow!("OpenAP aircraft has no wingspan"))?,
        };
        dimensions.validate()?;
        Ok(dimensions)
    }

    fn validate(self) -> Result<()> {
        ensure!(
            positive(self.length_m) && positive(self.wingspan_m),
            "invalid aircraft dimensions"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: String,
    /// Available obstacle-free corridor, NOT pavement width. This is a static
    /// eligibility check, not a swept-wing collision model for turns.
    pub clearance_width_m: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Leg {
    pub section: String,
    pub length_m: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Claim {
    pub reserved_by: Option<String>,
    pub occupied_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AircraftState {
    /// Distance along the route of the fuselage midpoint. In pushback this
    /// still increases along the assigned path, independent of nose heading.
    pub progress_m: f64,
    pub occupied: BTreeSet<String>,
    pub reserved: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub sections: BTreeMap<String, Claim>,
    pub aircraft: BTreeMap<String, AircraftState>,
}

#[derive(Clone, Debug, PartialEq)]
struct Aircraft {
    dimensions: Dimensions,
    margin_m: f64,
    spans: Arc<Vec<(String, f64, f64)>>,
    reserved_to_m: f64,
    half_extent_m: f64,
    state: AircraftState,
}

/// A single owner updates this tracker. All failing operations leave it intact.
/// A section can have only one reservation and occupant, always the same plane.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracker {
    sections: Arc<BTreeMap<String, Section>>,
    aircraft: BTreeMap<String, Aircraft>,
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

impl Tracker {
    pub fn new(sections: Vec<Section>) -> Result<Self> {
        ensure!(!sections.is_empty(), "no surface sections");
        let mut indexed = BTreeMap::new();
        for section in sections {
            ensure!(
                !section.id.trim().is_empty() && positive(section.clearance_width_m),
                "invalid section"
            );
            ensure!(
                !indexed.contains_key(&section.id),
                "duplicate section {}",
                section.id
            );
            indexed.insert(section.id.clone(), section);
        }
        Ok(Self {
            sections: Arc::new(indexed),
            aircraft: BTreeMap::new(),
        })
    }

    /// Register a plane at route distance zero, claiming its entire footprint.
    /// Margin is applied on EACH end and side. Routes may not repeat a section;
    /// `reroute` can replace a forward suffix without changing the occupied path.
    pub fn add_aircraft(
        &mut self,
        id: &str,
        route: Vec<Leg>,
        dimensions: Dimensions,
        margin_m: f64,
    ) -> Result<()> {
        ensure!(
            !id.trim().is_empty() && !self.aircraft.contains_key(id),
            "invalid or duplicate aircraft ID"
        );
        dimensions.validate()?;
        ensure!(
            margin_m.is_finite() && margin_m >= 0.0,
            "invalid clearance margin"
        );
        let half_extent_m = dimensions.length_m / 2.0 + margin_m;
        let width = dimensions.wingspan_m + 2.0 * margin_m;
        ensure!(
            half_extent_m.is_finite() && width.is_finite(),
            "clearance extent overflow"
        );
        ensure!(!route.is_empty(), "empty route");
        let mut seen = BTreeSet::new();
        let mut spans = Vec::new();
        let mut distance = 0.0;
        for leg in route {
            let section = self
                .sections
                .get(&leg.section)
                .ok_or_else(|| anyhow::anyhow!("unknown section {}", leg.section))?;
            ensure!(
                seen.insert(leg.section.clone()),
                "route repeats section {}",
                leg.section
            );
            ensure!(positive(leg.length_m), "invalid route length");
            ensure!(
                width <= section.clearance_width_m,
                "aircraft too wide for {}",
                leg.section
            );
            let end = distance + leg.length_m;
            ensure!(
                end.is_finite() && end > distance,
                "route distance overflow or precision loss"
            );
            spans.push((leg.section, distance, end));
            distance = end;
        }
        self.add_spans(id, spans, dimensions, margin_m)
    }

    /// Geographic adapters can supply overlapping/repeated resource intervals.
    /// Each interval is a conservative conflict area along route distance.
    /// Unlike `add_aircraft`, this does not imply a contiguous partition: the
    /// adapter must prove coverage and account for shared physical geometry.
    pub fn add_spans(
        &mut self,
        id: &str,
        spans: Vec<(String, f64, f64)>,
        dimensions: Dimensions,
        margin_m: f64,
    ) -> Result<()> {
        ensure!(
            !id.trim().is_empty() && !self.aircraft.contains_key(id),
            "invalid or duplicate aircraft ID"
        );
        dimensions.validate()?;
        ensure!(
            margin_m.is_finite() && margin_m >= 0.0,
            "invalid clearance margin"
        );
        let half_extent_m = dimensions.length_m / 2.0 + margin_m;
        let width = dimensions.wingspan_m + 2.0 * margin_m;
        ensure!(
            half_extent_m.is_finite() && width.is_finite(),
            "clearance extent overflow"
        );
        ensure!(!spans.is_empty(), "empty route");
        for (section, start, end) in &spans {
            let definition = self
                .sections
                .get(section)
                .ok_or_else(|| anyhow::anyhow!("unknown section {section}"))?;
            ensure!(
                start.is_finite() && end.is_finite() && end > start,
                "invalid section interval"
            );
            ensure!(
                width <= definition.clearance_width_m,
                "aircraft too wide for {section}"
            );
        }
        let mut aircraft = Aircraft {
            dimensions,
            margin_m,
            reserved_to_m: 0.0,
            spans: Arc::new(spans),
            half_extent_m,
            state: AircraftState {
                progress_m: 0.0,
                occupied: BTreeSet::new(),
                reserved: BTreeSet::new(),
            },
        };
        let occupied = aircraft.swept(0.0, 0.0);
        self.available(id, &occupied)?;
        aircraft.state.occupied = occupied.clone();
        aircraft.state.reserved = occupied;
        self.aircraft.insert(id.into(), aircraft);
        Ok(())
    }

    /// Atomically replace the forward reservation through this midpoint
    /// distance, including the leading half of the aircraft and its margin.
    /// Passing the current distance cancels only unoccupied future claims.
    pub fn reserve_to(&mut self, id: &str, progress_m: f64) -> Result<()> {
        let aircraft = self.get(id)?;
        aircraft.validate_progress(progress_m)?;
        let required = aircraft.swept(aircraft.state.progress_m, progress_m);
        self.available(id, &required)?;
        let aircraft = self.aircraft.get_mut(id).expect("validated aircraft");
        aircraft.state.reserved = required;
        aircraft.reserved_to_m = progress_m;
        Ok(())
    }

    /// Replace only the untraversed route of a stopped aircraft. The host must
    /// enforce stopping and route connectivity; this tracker checks footprint,
    /// width and identical distance intervals through the leading extent.
    /// Future reservations are cancelled, but occupied sections never release.
    pub fn reroute(&mut self, id: &str, route: Vec<Leg>) -> Result<()> {
        let old = self.get(id)?;
        let mut candidate = Self::new(self.sections.values().cloned().collect())?;
        candidate.add_aircraft(id, route, old.dimensions, old.margin_m)?;
        let new = candidate.get(id)?;
        let front = old.state.progress_m + old.half_extent_m;
        let prefix = |a: &Aircraft| {
            a.spans
                .iter()
                .filter(|(_, start, _)| *start <= front)
                .cloned()
                .collect::<Vec<_>>()
        };
        ensure!(
            prefix(old) == prefix(new),
            "reroute changes traversed or occupied route"
        );
        candidate.reserve_to(id, old.state.progress_m)?;
        candidate.advance(id, old.state.progress_m)?;
        let mut replacement = candidate.aircraft.remove(id).expect("candidate aircraft");
        ensure!(
            replacement.state.occupied == old.state.occupied,
            "reroute changes occupancy"
        );
        replacement.state.reserved = replacement.state.occupied.clone();
        self.available(id, &replacement.state.reserved)?;
        self.aircraft.insert(id.into(), replacement);
        Ok(())
    }

    /// Move only through reserved sections. Swept coverage prevents large
    /// steps from tunnelling across a conflict. Trailing sections release only
    /// AFTER the whole footprint clears their boundary (touching still counts).
    pub fn advance(&mut self, id: &str, progress_m: f64) -> Result<()> {
        let aircraft = self.get(id)?;
        aircraft.validate_progress(progress_m)?;
        for section in aircraft.swept(aircraft.state.progress_m, progress_m) {
            ensure!(
                aircraft.state.reserved.contains(&section),
                "unreserved section {section}"
            );
        }
        let occupied = aircraft.swept(progress_m, progress_m);
        let retained = aircraft.swept(progress_m, progress_m.max(aircraft.reserved_to_m));
        let aircraft = self.aircraft.get_mut(id).expect("validated aircraft");
        aircraft
            .state
            .reserved
            .retain(|section| retained.contains(section));
        aircraft.state.occupied = occupied;
        aircraft.state.progress_m = progress_m;
        Ok(())
    }

    /// Remove only after the aircraft has entirely left the tracked route.
    /// The caller must ensure that the space outside both route ends is safe.
    pub fn finish(&mut self, id: &str) -> Result<()> {
        ensure!(
            self.get(id)?.state.occupied.is_empty(),
            "aircraft still occupies surface"
        );
        self.aircraft.remove(id);
        Ok(())
    }

    /// Compact physical progress for controller observations; no cell arrays.
    pub fn traffic_summary(&self) -> serde_json::Value {
        serde_json::Value::Array(self.aircraft.iter().map(|(id,a)| serde_json::json!({"flight_id":id,"route_progress_m":a.state.progress_m,"occupied_section_count":a.state.occupied.len(),"reserved_section_count":a.state.reserved.len()})).collect())
    }

    /// Claimed sections only, for compact engine observations and event deltas.
    pub fn claims(&self) -> BTreeMap<String, Claim> {
        let mut claims = BTreeMap::new();
        for (id, aircraft) in &self.aircraft {
            for section in &aircraft.state.reserved {
                claims.insert(
                    section.clone(),
                    Claim {
                        reserved_by: Some(id.clone()),
                        occupied_by: aircraft
                            .state
                            .occupied
                            .contains(section)
                            .then(|| id.clone()),
                    },
                );
            }
        }
        claims
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut sections: BTreeMap<_, _> = self
            .sections
            .keys()
            .map(|id| (id.clone(), Claim::default()))
            .collect();
        for (id, aircraft) in &self.aircraft {
            for section in &aircraft.state.reserved {
                sections
                    .get_mut(section)
                    .expect("validated section")
                    .reserved_by = Some(id.clone());
            }
            for section in &aircraft.state.occupied {
                sections
                    .get_mut(section)
                    .expect("validated section")
                    .occupied_by = Some(id.clone());
            }
        }
        Snapshot {
            sections,
            aircraft: self
                .aircraft
                .iter()
                .map(|(id, a)| (id.clone(), a.state.clone()))
                .collect(),
        }
    }

    fn get(&self, id: &str) -> Result<&Aircraft> {
        self.aircraft
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unknown aircraft {id}"))
    }

    fn available(&self, id: &str, required: &BTreeSet<String>) -> Result<()> {
        for (other, aircraft) in &self.aircraft {
            if other != id {
                if let Some(section) = required.intersection(&aircraft.state.reserved).next() {
                    bail!(Busy {
                        section: section.clone(),
                        owner: other.clone()
                    });
                }
            }
        }
        Ok(())
    }
}

impl Aircraft {
    fn validate_progress(&self, progress: f64) -> Result<()> {
        ensure!(
            progress.is_finite() && progress >= self.state.progress_m,
            "progress must be finite and monotonic"
        );
        ensure!(
            (progress + self.half_extent_m).is_finite(),
            "footprint overflow"
        );
        Ok(())
    }

    fn swept(&self, from: f64, to: f64) -> BTreeSet<String> {
        covered_sections(&self.spans, from, to, self.half_extent_m)
    }
}

/// Structured contention, so engine adapters never parse human error messages.
#[derive(Debug)]
pub struct Busy {
    pub section: String,
    pub owner: String,
}
impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "section {} reserved by {}", self.section, self.owner)
    }
}
impl std::error::Error for Busy {}

/// Shared interval query for movement enforcement and operational relationships.
pub(crate) fn covered_sections(
    spans: &[(String, f64, f64)],
    from: f64,
    to: f64,
    half_extent_m: f64,
) -> BTreeSet<String> {
    let low = from - half_extent_m;
    let high = to + half_extent_m;
    spans
        .iter()
        .filter(|(_, start, end)| *start <= high && *end >= low)
        .map(|(id, _, _)| id.clone())
        .collect()
}
