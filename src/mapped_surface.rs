//! Conservative spatial sections derived from the actual mapped ground tracks.
//! Stable grid IDs make shared and crossing geometry share resources even when
//! route files use different waypoint densities or opposite directions.
use crate::{domain::Observation, mapped_operations::Track};
use serde::Deserialize;
use shadow_tower::{
    operations_surface::{Paths, Plan, Route},
    surface::{Dimensions, Section},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub following: Option<shadow_tower::operations_surface::Following>,
    pub origin_lat: f64,
    pub origin_lon: f64,
    pub cell_m: f64,
    pub dimensions: Dimensions,
    pub margin_m: f64,
    pub dimensions_source: String,
}
impl Config {
    fn xy(&self, p: &Observation) -> (f64, f64) {
        (
            (p.longitude - self.origin_lon) * 111195.080 * self.origin_lat.to_radians().cos(),
            (p.latitude - self.origin_lat) * 111195.080,
        )
    }
    pub fn bounds(&self, id: &str) -> Option<[f64; 4]> {
        let mut parts = id.strip_prefix("taxi/")?.split('/');
        let x: i32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        let dx = self.cell_m / (111195.080 * self.origin_lat.to_radians().cos());
        let dy = self.cell_m / 111195.080;
        Some([
            self.origin_lat + y as f64 * dy,
            self.origin_lon + x as f64 * dx,
            self.origin_lat + (y + 1) as f64 * dy,
            self.origin_lon + (x + 1) as f64 * dx,
        ])
    }
    pub fn build(&self, tracks: &BTreeMap<String, Vec<Track>>) -> anyhow::Result<Plan> {
        anyhow::ensure!(
            self.origin_lat.is_finite()
                && self.origin_lat.abs() < 80.0
                && self.origin_lon.is_finite()
                && self.origin_lon.abs() <= 180.0
                && (5.0..=50.0).contains(&self.cell_m),
            "invalid surface grid"
        );
        anyhow::ensure!(
            self.dimensions.length_m.is_finite()
                && (1.0..=100.0).contains(&self.dimensions.length_m)
                && self.dimensions.wingspan_m.is_finite()
                && (1.0..=100.0).contains(&self.dimensions.wingspan_m)
                && self.margin_m.is_finite()
                && (0.0..=20.0).contains(&self.margin_m)
                && !self.dimensions_source.trim().is_empty(),
            "invalid mapped aircraft envelope"
        );
        let mut flights = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for (id, stages) in tracks {
            let departure = self.route([&stages[0], &stages[1]])?;
            let arrival = self.route([&stages[5], &stages[6]])?;
            ids.extend(
                departure
                    .spans
                    .iter()
                    .chain(&arrival.spans)
                    .map(|(id, _, _)| id.clone()),
            );
            flights.insert(id.clone(), Paths { departure, arrival });
        }
        anyhow::ensure!(ids.len() <= 20000, "too many surface sections");
        Ok(Plan {
            following: self.following.clone(),
            dimensions: self.dimensions,
            margin_m: self.margin_m,
            sections: ids
                .into_iter()
                .map(|id| Section {
                    id,
                    clearance_width_m: self.dimensions.wingspan_m + 2.0 * self.margin_m,
                })
                .collect(),
            flights,
        })
    }
    fn cover(
        &self,
        (ax, ay): (f64, f64),
        (bx, by): (f64, f64),
        distance: f64,
        intervals: &mut BTreeMap<String, Vec<(f64, f64)>>,
    ) {
        let length = (bx - ax).hypot(by - ay);
        // Swept lateral strip; one metre padding covers interpolation
        // and projected-distance approximation. Longitudinal extent
        // is applied by Tracker, not doubled in this geometry adapter.
        let radius = self.dimensions.wingspan_m / 2.0 + self.margin_m;
        let nx = -(by - ay) / length * radius;
        let ny = (bx - ax) / length * radius;
        let steps = length.ceil() as usize;
        for i in 0..steps {
            let u = i as f64 / steps as f64;
            let v = (i + 1) as f64 / steps as f64;
            let x0 = ax + (bx - ax) * u;
            let x1 = ax + (bx - ax) * v;
            let y0 = ay + (by - ay) * u;
            let y1 = ay + (by - ay) * v;
            let minx = ((x0.min(x1) - nx.abs() - 1.0) / self.cell_m).floor() as i32;
            let maxx = ((x0.max(x1) + nx.abs() + 1.0) / self.cell_m).floor() as i32;
            let miny = ((y0.min(y1) - ny.abs() - 1.0) / self.cell_m).floor() as i32;
            let maxy = ((y0.max(y1) + ny.abs() + 1.0) / self.cell_m).floor() as i32;
            for x in minx..=maxx {
                for y in miny..=maxy {
                    let dx = (x as f64 + 0.5) * self.cell_m - (x0 + x1) / 2.0;
                    let dy = (y as f64 + 0.5) * self.cell_m - (y0 + y1) / 2.0;
                    let tx = (bx - ax) / length;
                    let ty = (by - ay) / length;
                    let cell_radius = self.cell_m / 2.0 * (tx.abs() + ty.abs());
                    if (dx * tx + dy * ty).abs() > length / (2.0 * steps as f64) + 1.0 + cell_radius
                        || (-dx * ty + dy * tx).abs() > radius + 1.0 + cell_radius
                    {
                        continue;
                    }

                    intervals
                        .entry(format!("taxi/{x}/{y}"))
                        .or_default()
                        .push((distance + length * u, distance + length * v));
                }
            }
        }
    }
    fn route(&self, tracks: [&Track; 2]) -> anyhow::Result<Route> {
        let mut distance = 0.0;
        let mut stages = vec![];
        let mut intervals: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
        for track in tracks {
            let mut samples = vec![distance];
            for pair in track.frames.windows(2) {
                let (ax, ay) = self.xy(&pair[0]);
                let (bx, by) = self.xy(&pair[1]);
                let length = (bx - ax).hypot(by - ay);
                anyhow::ensure!(
                    length.is_finite() && length <= 20.0,
                    "invalid ground sampling step"
                );
                if length > 0.000001 {
                    self.cover((ax, ay), (bx, by), distance, &mut intervals);
                    distance += length;
                }
                samples.push(distance);
            }
            stages.push(samples);
        }
        // Extend the centerline at both ends so the initial/parked fuselage
        // does not lose the portion behind the first or beyond the last point.
        let extent = self.dimensions.length_m / 2.0 + self.margin_m;
        let first = &tracks[0].frames;
        let last = &tracks[1].frames;
        let a = self.xy(&first[0]);
        let b = self.xy(&first[1]);
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        anyhow::ensure!(length > 0.0, "stationary route entry");
        self.cover(
            (
                a.0 - (b.0 - a.0) / length * extent,
                a.1 - (b.1 - a.1) / length * extent,
            ),
            a,
            -extent,
            &mut intervals,
        );
        let a = self.xy(&last[last.len() - 2]);
        let b = self.xy(&last[last.len() - 1]);
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        anyhow::ensure!(length > 0.0, "stationary route exit");
        self.cover(
            b,
            (
                b.0 + (b.0 - a.0) / length * extent,
                b.1 + (b.1 - a.1) / length * extent,
            ),
            distance,
            &mut intervals,
        );
        let mut spans = vec![];
        for (id, mut pieces) in intervals {
            pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f64, f64)> = vec![];
            for (start, end) in pieces {
                if let Some(last) = merged.last_mut().filter(|last| start <= last.1 + 0.000001) {
                    last.1 = last.1.max(end);
                } else {
                    merged.push((start, end));
                }
            }
            spans.extend(merged.into_iter().map(|(a, b)| (id.clone(), a, b)));
        }
        let position = |o: &Observation| shadow_tower::ground::Position {
            latitude_deg: o.latitude,
            longitude_deg: o.longitude,
        };
        Ok(Route {
            spans,
            stages,
            anchors: vec![
                position(&tracks[0].frames[0]),
                position(tracks[0].frames.last().unwrap()),
                position(tracks[1].frames.last().unwrap()),
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_and_reversed_paths_share_spatial_ids_without_shared_vertices() {
        let config = Config {
            following: None,
            origin_lat: 45.59,
            origin_lon: -122.6,
            cell_m: 5.,
            dimensions: Dimensions {
                length_m: 37.57,
                wingspan_m: 35.8,
            },
            margin_m: 2.,
            dimensions_source: "fixture".into(),
        };
        let mut horizontal = BTreeMap::new();
        let mut vertical = BTreeMap::new();
        let mut reverse = BTreeMap::new();
        config.cover((-60., 0.), (60., 0.), 0., &mut horizontal);
        config.cover((0., -60.), (0., 60.), 0., &mut vertical);
        config.cover((60., 0.), (-60., 0.), 0., &mut reverse);
        let keys =
            |m: &BTreeMap<String, Vec<(f64, f64)>>| m.keys().cloned().collect::<BTreeSet<_>>();
        assert_eq!(keys(&horizontal), keys(&reverse));
        assert!(keys(&horizontal).intersection(&keys(&vertical)).count() > 0);
        assert!(horizontal.contains_key("taxi/0/0"));
        let bounds = config.bounds("taxi/0/0").unwrap();
        assert_eq!(bounds[0], config.origin_lat);
        assert_eq!(bounds[1], config.origin_lon);
        assert!(bounds[2] > bounds[0] && bounds[3] > bounds[1]);
    }
}
