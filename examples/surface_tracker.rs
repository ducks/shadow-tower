//! Run a configured section-tracker exercise with local OpenAP aircraft data.
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use shadow_tower::surface::{Dimensions, Leg, Section, Tracker};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    sections: Vec<Section>,
    aircraft: Vec<Aircraft>,
    actions: Vec<Action>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Aircraft {
    id: String,
    aircraft_type: String,
    margin_m: f64,
    route: Vec<Leg>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Reserve {
        aircraft: String,
        progress_m: f64,
        #[serde(default)]
        blocked: bool,
    },
    Advance {
        aircraft: String,
        progress_m: f64,
    },
    Finish {
        aircraft: String,
    },
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    ensure!(
        args.len() == 2,
        "usage: surface_tracker SCENARIO.json OPENAP_DATA_DIR"
    );
    let scenario: Scenario = serde_json::from_slice(&std::fs::read(&args[0])?)?;
    let database = openap_rs::Database::open(&args[1])?;
    let mut tracker = Tracker::new(scenario.sections)?;
    for plane in scenario.aircraft {
        let properties = database.aircraft(&plane.aircraft_type)?;
        tracker.add_aircraft(
            &plane.id,
            plane.route,
            Dimensions::from_openap(&properties)?,
            plane.margin_m,
        )?;
    }
    println!("{}", serde_json::json!({"initial": tracker.snapshot()}));
    for (index, action) in scenario.actions.into_iter().enumerate() {
        let mut blocked_reason = None;
        match action {
            Action::Reserve {
                aircraft,
                progress_m,
                blocked,
            } => {
                let before = tracker.snapshot();
                let result = tracker.reserve_to(&aircraft, progress_m);
                if blocked {
                    let error = result.expect_err("expected blocked reservation");
                    // Expected blocking must be contention, not invalid input.
                    ensure!(
                        error.to_string().contains(" reserved by "),
                        "unexpected rejection: {error}"
                    );
                    ensure!(
                        tracker.snapshot() == before,
                        "blocked request changed state"
                    );
                    blocked_reason = Some(error.to_string());
                } else {
                    result.with_context(|| format!("action {index}"))?;
                }
            }
            Action::Advance {
                aircraft,
                progress_m,
            } => tracker.advance(&aircraft, progress_m)?,
            Action::Finish { aircraft } => tracker.finish(&aircraft)?,
        }
        println!(
            "{}",
            serde_json::json!({"action": index, "blocked_reason": blocked_reason, "state": tracker.snapshot()})
        );
    }
    Ok(())
}
