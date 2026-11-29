# Airport packages and the round-trip engine

The single-aircraft departure/circuit/landing/return engine reads airport-specific
inputs from a versioned scenario package. PDX is the bundled default, not a
required airport identifier in the movement or clearance logic.

This refactor supports running the same local round-trip lifecycle at another
configured airport. It does not implement flights between airports, multi-aircraft
scheduling, conflict resolution, or automatic approval of imported taxi routes.

## Run a package

The bundled PDX package is `config/kpdx-scenario.json`. It remains embedded for
existing commands; no external file path is required. To load a package at runtime:

```sh
SHADOW_SCENARIO=/absolute/path/to/scenario.json \
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=configured \
SHADOW_CIRCUIT=1 SHADOW_LANDING=1 SHADOW_ARRIVAL_TAXI=1 \
SHADOW_GROUND_CONTROLLER=scripted SHADOW_TOWER_CONTROLLER=scripted \
SHADOW_TURNAROUND_SECONDS=30 SHADOW_DEPARTURE_STEP_SECONDS=5 \
cargo run
```

Paths inside a manifest resolve relative to the manifest, not the process working
directory. The package is loaded and validated once at startup. Changing it
requires restarting, but does not require editing or rebuilding the engine.
`SHADOW_TAXI_DEMO=c12` remains a compatibility alias for `configured`;
it selects the loaded package's departure route, not a hardcoded stand.

## Package contents

See the PDX manifest for the complete version-1 schema. Unknown manifest fields
are rejected so configuration typos do not silently take effect.

| Input | Role |
| --- | --- |
| `id`, `version` | Scenario identity and manifest schema |
| `airport` | Airport TOML: identity, map center/radius and runway geometry |
| `runway_geometry` | Exact name of the active runway record; array order is irrelevant |
| `elevation_m` | Assumed field elevation in metres MSL for departure, taxi and landing |
| `callsign` | Simulated flight identity shown in observations, board and radio |
| `departure_taxi` | Connected pushback, taxi-to-hold and lineup stages |
| `circuit` | Airborne route joined to the scripted departure endpoint |
| `arrival_taxi` | Connected runway-exit and taxi-to-stand stages |
| `traced_taxi` | Optional alternate short taxi experiment |
| `context`, `pavement` | Optional map geometry and retained provenance |
| `radio` | Airport/facility, runway, stand, hold point, exit and route descriptions |
| Landing parameters | Touchdown fraction/speed and landing-only rollout stop fraction |

Runway geometry is oriented from departure end A toward B. Its first designation
must match the scenario's radio runway. Reverse-direction operation needs a
correspondingly oriented runway record and routes; the engine does not silently
reverse geometry. Version 1 assumes a single field elevation.

Arrival-taxi mode pins the rollout stop to the first exit waypoint. Landing-only
mode uses the configured rollout-stop fraction. Taxi speed and rounded ground
paths come from route data. Flight performance remains illustrative; moving the
inputs into configuration does not establish aircraft suitability.

## Module boundaries

- `airport_package.rs` resolves files, binds the selected runway and validates
  cross-file references and stage connections. Bundled PDX asset references live
  at this boundary.
- `flight_plan.rs` constructs flight intent from the resolved package and
  execution options; it does not grant movement permission.
- `departure.rs`, `circuit.rs`, `landing.rs` and `arrival_taxi.rs` advance
  movement using supplied runway/route data and elevation.
- `clearance.rs` validates decisions and renders radio from the plan's assigned
  operational names. Decisions retain those names in their saved context.
- `server.rs` coordinates time, permissions, reset/turnaround and broadcasts.
- `store.rs` persists plans, decisions and events. It obtains occupancy runway
  identity from the persisted flight plan rather than supplying a runway name.
- The map/header, runway list, stand/hold labels, schedule and model context use
  the loaded airport and flight plan. Live polling bounds and arrival/departure
  distance inference also use the configured airport center/radius.

The older synthetic shadow traffic and four-arrival toy demo remain explicit
bundled fixtures. Custom packages support departure and live modes; attempting
those legacy fixture modes with an external package fails rather than showing
PDX traffic under a different airport label. The OpenAP option remains a separate
departure profile; the configured circuit is attached only to its matching
scripted departure route.

## Validation and history

Loading checks schema version, finite coordinates and parameters, unique runway
names, selected runway, airport/stand/runway identities, stage continuity, lineup
on the selected runway, departure-to-circuit continuity, exit after touchdown,
and return to the departure stand. Invalid packages fail before flight creation.

These checks validate a connected simulation package, not a real-world taxi
clearance, pavement envelope, terrain clearance or aircraft performance.
Source review and route-generation evidence remain necessary.

Each flight stores a new plan with scenario ID, operational radio assignment,
routes, and actual movement milestones. Reset restores startup package geometry,
clears previous permissions, and creates a fresh flight. Exact replay retains its
recorded airport/plan; a different-airport recording is rejected by this server.
Old records lacking the new optional fields still deserialize. Legacy runway
records without an elevation field retain their historical 10 m default.

## Portability regression fixture

`tests/fixtures/alternate-airport/` is **fictional test data**, not a second airport
feature or a Seattle implementation. It rotates and relocates the PDX movement
geometry, changes field elevation to 250 m, uses different operational names and
puts the selected runway second in the runway array.

```sh
cargo test
cargo build
TEST_ALTERNATE_AIRPORT=1 python3 tests/mock_circuit.py
```

The test exercises the full trip, radio, occupancy history, display identity,
pause, recording, replay and reset. It checks that observations remain near the
fixture's location and that ground altitude matches its elevation. Negative
loader tests reject invalid versions, wrong airport/stand/runway references and
disconnected routes. The fixture can be regenerated with
`python3 tests/build_alternate_airport.py`; it is never used by the public PDX demo.
