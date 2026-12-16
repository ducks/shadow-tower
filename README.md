# Shadow Tower

An experimental airport simulation with a shared, continuously running flight: push back from C12, taxi to runway 10L, fly a local circuit, land, exit via A4, and return to the stand. Controllers can use a language model or an explicit scripted baseline; movement requires validated clearances and pilot readbacks recorded in SQLite.

**This is entertainment, not an aviation tool.** Aircraft motion is simplified, routes contain reviewed assumptions, and modeled resource conflicts are not a complete aviation safety model. Nothing transmits radio or controls real aircraft.

![PDX airport map with structured buildings and taxiways, simulated radio, and flight status](docs/screenshots/pdx-airport.png)

The same flight can be viewed at airport scale or across its fictional circuit:

![Rounded fictional PDX circuit displayed on the zoomable map](docs/screenshots/pdx-circuit.png)

Screenshots show the scripted-controller demo. Map data includes © OpenStreetMap contributors; source attribution and route provenance are retained in the app and [airport data notes](docs/airport-data.md).

## Run the full round trip

With Rust installed, run this from the repository root and open <http://127.0.0.1:8080>:

```sh
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=configured \
SHADOW_CIRCUIT=1 SHADOW_LANDING=1 SHADOW_ARRIVAL_TAXI=1 \
SHADOW_GROUND_CONTROLLER=scripted SHADOW_TOWER_CONTROLLER=scripted \
SHADOW_TURNAROUND_SECONDS=30 SHADOW_DEPARTURE_STEP_SECONDS=5 \
SHADOW_ASSESS_SECONDS=1 SHADOW_RADIO_INTERVAL_SECONDS=0 \
SHADOW_TTS_PROVIDER=none cargo run --release --locked
```

No API keys, map service, speech setup, or OpenAP data are required for this demo. After parking, the server waits 30 seconds and starts a fresh flight with new clearances. Everyone connected to that server sees the same state. Flight history and saved recordings use `data/` by default; set `SHADOW_DATA_DIR` to keep them elsewhere.

This runs locally. Add `SHADOW_VIEW_ONLY=1` for a shared viewing page: visitors
can explore the map, read radio/history and control their own audio, but all
`/control/*` requests return 403. The automatic flight loop continues.
Without this setting, controls remain unauthenticated for local development.
See [DEPLOY.md](DEPLOY.md) before exposing the server publicly.

## Project direction

The [published procedure context](docs/published-procedures.md) adds FAA cycle 2612
LAVAA SEVEN departure and RNAV (GPS) Y runway 10L approach knowledge, including
named fixes, ordered legs and restrictions. The optional procedure-context scenario
passes per-flight route intent to the controller. The published-departures scenario
now executes heading/intercept and track-to-fix geometry with explicit simulation
profiles, handing aircraft off three nautical miles beyond runway release. Approaches
remain reference data; the original return-loop scenario is unchanged.

The [surface section tracker](docs/surface-tracker.md) is the next ground-movement
foundation: independent reservations and occupancy with aircraft-length clearance.
It has a headless intersection exercise and an opt-in PDX mapped preview with
concurrent ground movement. See its documentation for the run command. Bounded
model trials use graph-based observations. Live segmented runs support incremental
durable publication and a scripted or model controller; see
[live rolling operations](docs/live-rolling-operations.md). The
[operational graph](docs/operational-graph.md) connects these routes and explains
current clearance blockers and downstream shared resources. A separate headless
[opposing-taxi experiment](docs/opposing-taxi.md) reports circular waits and
resolves a configured fixture through a passing-bay route, with verified replay.

See the [vision](docs/vision.md), [target architecture](docs/architecture.md), [roadmap](docs/roadmap.md), [current implementation](docs/current-implementation.md), and [foundation audit](docs/foundation-audit.md). The first three describe intended capabilities, not claims of current functionality.

## Run locally

Install Rust and run `cargo run`, then open <http://127.0.0.1:8080>. By default, the app polls anonymous OpenSky traffic; access and availability are subject to OpenSky's terms and rate limits. To run without any external service:

```sh
SHADOW_TELEMETRY=synthetic cargo run
```

Synthetic flight paths are scripted; speech is never scripted. Without a configured language model the radio stays silent. HTMX is served locally; no CDN is required.

## Airport and scenario configuration

The round-trip engine loads a versioned airport/scenario package. PDX is the
bundled default. Set `SHADOW_SCENARIO=/path/to/scenario.json` and
`SHADOW_TAXI_DEMO=configured` to supply runway geometry, routes, stand, callsign,
radio assignments and elevation without changing engine code. See
[airport packages](docs/airport-packages.md) for the schema, validation and scope.
The older synthetic and four-arrival demos remain bundled fixtures.

## AI radio and local speech

Configure an OpenAI-compatible chat-completions endpoint and a model. Models make controller decisions and pilot acknowledgements, validated and labeled fictional. Ground and landing radio wording comes from validated structured decisions; takeoff and cockpit dialogue can be model-generated. Use your provider's full chat-completions URL:

```sh
export SHADOW_LLM_ENDPOINT=https://example.com/v1/chat/completions
export SHADOW_LLM_MODEL=your-model-id
export SHADOW_LLM_KEY=your-api-key # omit for a local endpoint that needs no key
cargo run
```

`SHADOW_LLM_MAX_TOKENS` caps each completion (default 1,024; range 128–4,096).
Reasoning models may spend this allowance on reasoning as well as the JSON reply.
A truncated or invalid reply grants no permission; increase the allowance if
provider responses end with `finish_reason: length`. This is separate from input
context size.

For speech, install Piper and download compatible voice model files and their accompanying Piper configuration files. Set the executable and model paths; they may point to different voices:

```sh
export SHADOW_PIPER_BIN=/path/to/piper
export SHADOW_PIPER_CONTROLLER_MODEL=/path/to/controller.onnx
export SHADOW_PIPER_PILOT_MODEL=/path/to/pilot.onnx
```

Piper runs locally and writes WAV files under `data/audio/`, which the browser plays sequentially after you enable audio. `SHADOW_RADIO_FX=1` enables optional FFmpeg radio filtering. Without Piper, generated transcripts are still visible but have no audio. A local model server and local Piper work without sending radio text to a hosted model provider; a remote model endpoint receives its prompts and traffic context.

### Hosted speech with OpenRouter

To use OpenRouter instead of local Piper, choose an MP3-capable speech model and two voices supported by that model:

```sh
export SHADOW_TTS_PROVIDER=openrouter
export SHADOW_TTS_KEY=your-openrouter-api-key
export SHADOW_TTS_MODEL=mistralai/voxtral-mini-tts-2603
export SHADOW_TTS_CONTROLLER_VOICE=en_paul_neutral
export SHADOW_TTS_PILOT_VOICE=en_paul_neutral # replace with another voice supported by your model
```

The app sends each generated transmission to OpenRouter and saves its MP3 response locally. Hosted speech may incur charges and requires internet access; text is sent to the provider. See [OpenRouter's speech guide](https://openrouter.ai/blog/tutorials/text-to-speech/) for available model and voice IDs and current prices. This integration requests MP3; models that only return PCM are not supported yet. `SHADOW_RADIO_FX=1` also works with hosted speech when FFmpeg can encode MP3. Set `SHADOW_TTS_PROVIDER=piper` for local speech (the default), or `none` for transcripts without speech.

The controller periodically reviews the traffic snapshot and recent dialogue and decides whether to speak and which aircraft to contact. Exchanges are separated by at least 25 seconds by default (`SHADOW_RADIO_INTERVAL_SECONDS`). Observed and scripted aircraft do not follow the fictional instructions.

## Controllable arrival

Start `SHADOW_TELEMETRY=simulation cargo run` for a small sequence of four inbound aircraft. Their fictional plans use a three-minute spacing inspired by the October 2025 PDX morning arrival wave; arrivals overlap for up to six minutes each. The simplified paths and spacing do not reproduce real traffic or sequencing. Each window ends without a simulated landing. The airport flight board shows the synthetic plans and their status. The AI can decide to issue a true-heading or altitude instruction or remain silent. After a validated pilot reply, the toy flight model turns at up to three degrees per second or climbs/descends at up to 1,000 feet per minute and updates the radar; select the aircraft to see its assignments. This is a simple experiment, not real flight dynamics. It does not yet simulate landing, airspace rules, or controller safety. Synthetic and recorded shadow traffic remain separate and cannot be steered.

## Scripted departure

Run `SHADOW_TELEMETRY=departure cargo run` to watch one fictional scheduled flight begin on runway 10L, accelerate, lift off, and climb out. The aircraft waits for an AI-generated takeoff clearance and pilot acknowledgement; then its motion follows a scripted profile based on configured runway endpoints. Without a configured model, it stays on the runway. The board shows its phase, and the runway indicator describes simulated occupancy. The departure stops after about 150 seconds; it does not yet return or land. The geometry, altitude and movement are illustrative, not real aviation procedures.

To use the OpenAP-backed departure instead, supply an existing OpenAP 2.6.2 data directory. Cargo downloads [openap-rs](https://crates.io/crates/openap-rs) from crates.io; no sibling checkout is needed:

```sh
SHADOW_TELEMETRY=departure SHADOW_OPENAP_DATA_DIR=/path/to/openap/data cargo run
```

The **Set the scene** selector can start either departure or return to the server’s original session; switching creates a fresh flight. The OpenAP option is available when its data directory is configured at server startup.

`SHADOW_OPENAP_AIRCRAFT` selects the type (default `A320`). The Rust library generates the one-second climb rows; Shadow Tower projects their distance along the configured runway heading and ends the scene at 1,000 m above the assumed runway elevation of 10 m. The projection, runway occupancy estimate and completion height are Shadow Tower simulation behavior, not OpenAP outputs. There are no turns, return flight or landing. If no data directory is supplied, the original scripted departure remains available.

Set `SHADOW_DEPARTURE_RELEASE_TICK` to a nonnegative simulation tick to delay the single departure. Before that tick the flight appears as scheduled, without an aircraft on the runway; the default is tick 0. This is a first scheduling slice, not yet a general flight-plan scheduler.

For an experimental gate-to-runway sequence, add `SHADOW_TAXI_DEMO=1`. The aircraft waits briefly at a fictional gate and follows an invented ground route to the runway before the controller can issue takeoff clearance. The route is not real PDX taxiway data, and taxi is automatic; taxi clearances, ground traffic, and conflict detection are not modeled. The default departure still starts on the runway.

For the aerial-traced K1 connector experiment, use `SHADOW_TAXI_DEMO=traced`
with departure mode. The aircraft starts on a short taxiway segment, follows the
estimated centerline, and waits short of runway 10L. A valid takeoff clearance and
pilot readback release lineup and then takeoff. This combines lineup and takeoff
authority for the demo; separate taxi/lineup clearances are not implemented. The
route starts on K1, not at a gate. Scroll or pinch to zoom into K1 and drag to pan. **Fit airport** resets the map. Without a model it taxis to the hold point and stays there. See the
[trace evidence and limitations](docs/airport-data.md#k1-connector-trace).

For the C12 stand departure, use `SHADOW_TAXI_DEMO=c12`:

```sh
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=c12 cargo run
```

The pilot requests pushback at the mapped C12 stand. A matched controller approval
and pilot readback must be saved before the aircraft pushes back tail-first at
1.5 m/s. After ten seconds for simulated tug disconnect, it requests taxi. A second
accepted decision releases the 4 m/s taxi to the reviewed K1 hold point. The existing
separate takeoff clearance and readback release lineup and takeoff. Purple shows
pushback, cyan forward taxi, and orange lineup.

Without a configured model, it stays at the stand. For a deterministic ground-radio
demo, set `SHADOW_GROUND_CONTROLLER=scripted`; this explicitly labeled baseline
approves pushback and taxi through the same validation and storage path. It does
not grant takeoff permission. With a model, controller approval/hold and pilot
readback/unable are structured responses; the simulator renders their radio wording
from the assigned route. This is not unrestricted route planning.

The pushback curve and rounded taxi corners are generated simulation geometry,
not a published pushback procedure or aircraft-envelope validation. A separately
reviewed apron connection removes a source-data backtracking kink. Source paths,
review decisions and movement assumptions are retained in recordings. See
[C12 movement generation](docs/airport-data.md#c12-movement-generation).

## Flight plans

Each new simulated departure has a stored flight plan with a unique ID and revision,
flight identity and callsign, departure and destination airports, starting stand when
known, planned runway, ground-route ID, and scheduled release tick. The current
scenario expresses a fictional PDX local circuit and return; departure is
implemented, with optional circuit movement up to return entry. It does not assign
published airborne waypoints or procedures.

For the scripted C12 scenario, the plan now includes a six-waypoint fictional
return route from the departure endpoint toward 10L. Select **View planned
circuit** below the map to inspect its rounded corners, and **Fit airport** to return
to the ground view. SIM-prefixed names are invented. The route does not represent
published fixes, a validated procedure, or an approach clearance.
The OpenAP and other departure variants do not attach this route because their
handoff geometry differs.

Circuit movement is optional. To run the C12 departure and return to a point before
approach with deterministic ground and tower radio:

```sh
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=c12 SHADOW_CIRCUIT=1 \
SHADOW_GROUND_CONTROLLER=scripted SHADOW_TOWER_CONTROLLER=scripted cargo run
```

The baseline uses the existing persisted clearance/readback gates and labels its
controller source. Takeoff clearance includes the configured circuit. After departure,
the aircraft follows rounded turns and altitude targets, then the simulation pauses
at return entry. Without the landing option it does not land. Set `SHADOW_DEPARTURE_STEP_SECONDS=5` to advance
five simulated seconds per tick. The map clock and milestones use simulation time.
Without `SHADOW_CIRCUIT=1`, departure still ends at the original completion point.
Without a tower model or the explicit scripted tower, it still holds at K1.

Add `SHADOW_LANDING=1` to that circuit command to enable a separately cleared
approach, touchdown and rollout on runway 10L. At return entry the simulation holds
its clock while the pilot requests landing. A matched tower approval and pilot
readback must commit before descent begins. The scripted tower can provide that
exchange; a configured model can approve or withhold it through the same checks.

Landing reserves 10L during approach. After touchdown the runway remains occupied.
By default the simulation finishes stopped on the runway after rollout. Add
`SHADOW_ARRIVAL_TAXI=1` for an A4 exit and return to C12: the pilot requests a
separate exit/taxi clearance, the runway stays occupied through the exit, and the
aircraft parks at C12. This option uses an earlier rollout stop before A4. Descent and braking are illustrative profiles,
not validated aircraft performance. Landing geometry, decisions, radio and actual
milestones remain in the flight history and recording.

For periodic fresh AI flights with replay between runs, set
`SHADOW_BROADCAST_INTERVAL_SECONDS=3600` (or another 60–86,400 second interval),
configure your model, and leave both scripted-controller settings and
`SHADOW_TURNAROUND_SECONDS` unset. The page labels live/replayed flights and shows
the recording time. The latest completed recording survives restarts; failed
fresh attempts fall back after a configurable timeout. See
[scheduled replay](docs/scheduled-replay.md) for configuration and operating details.

For a continuously running shared airport demo, add
`SHADOW_TURNAROUND_SECONDS=30`. After parking at C12, the server waits 30
wall-clock seconds, then creates a fresh flight and repeats the route with new
clearances. All viewers watch the same flight. Pause also freezes the turnaround;
replay cancels it. Leaving this setting unset preserves the stop-at-C12 behavior.
The wait accepts 1–3,600 seconds and requires the arrival-taxi departure scenario.
Each trip retains its SQLite history, but resets the current in-memory recording
and transcript; it does not automatically save a recording or prune old history.

Ground, tower and pilot model exchanges receive that shared plan alongside the
current aircraft state. Movement decisions reference its exact ID and revision.
A plan records intent, not permission: pushback, taxi and takeoff still need their
own accepted clearances. The existing release tick controls when a flight becomes
eligible; a multi-flight scheduler and plan editing are not implemented.

Select CASCADE21 in the traffic board to read its plan summary. The full plan is
available in `/state`, `/flights`, the `flight_plan_created` history event, and saved
recordings. Plan creation and flight creation commit together. Reset creates a new
flight and plan; older stored flights and recordings without plans remain readable.

The flight board below the map shows scheduled release and the first observed
pushback, taxi, takeoff roll, initial climb, and departure completion times. Circuit
runs also show circuit start and return entry. Times use the
plan's simulation seconds per tick, not wall-clock time. Unobserved phases remain
blank of timestamps; a clearance alone does not count as movement. Saved recordings
retain these milestones. `/flights/{id}/progress` reconstructs them from persisted
phase events, including after restart. A release is eligibility, not a promised
takeoff time; separate target times for later milestones are not assigned yet.

## Flight history

In controllable-arrival mode, each new flight has a unique ID and is stored in `data/flights.sqlite3` (or the configured `SHADOW_DATA_DIR`). Its latest simulated observation and assigned heading are checkpointed, while flight creation, radio transmissions, and accepted heading assignments are recorded as ordered events. Select **View flight event history** to inspect the current flight, or query `/flights` and `/flights/{id}/events` for JSON. These endpoints expose local session data; the server has no authentication.

Each scripted departure gets a new pilot identity tied to its flight. Its radio history is recorded, and the pilot receives its own aircraft and flight-scoped context rather than the full traffic list. In departure mode, a separate cockpit channel can play one AI-generated pilot remark when the aircraft enters initial climb. Use the Tower/Cockpit buttons to switch channels and the Play control to hear saved lines. Cockpit lines are recorded in the flight history and included in saved session replay. Persistent identities for arrival-mode pilots and multi-person cockpit conversations are not implemented yet.

C12 movement decisions (pushback, taxi and optional landing) are stored in SQLite alongside flight events. Each decision
has its own ID, flight and pilot identity, assigned route, action, controller source,
and simulation tick. Its lifecycle is `requested → issued → read_back → accepted`,
with held, rejected and cancelled outcomes also recorded. Radio events link to the
decision ID. The latest decision state and each history event are committed together;
movement changes only after acceptance is committed. Wrong-route readbacks,
duplicate acceptance and responses arriving after a reset cannot authorize movement.

A database write failure pauses the simulation. Stored history survives process restarts, but a restart or reset creates a new flight rather than automatically resuming the old one. Position history is not stored in SQLite; use a saved recording for replay. Live observations and scripted shadow traffic are not stored as simulated flights. This is an experimental record of the simulation, not an operational ATC log.

## Recording

Start, pause, and save using the controls. Save writes `data/session.json` (overwriting the previous saved session). **Replay** plays that file exactly, with no new LLM or TTS requests. **AI replay** uses the same recorded aircraft positions but generates new fictional dialogue when the configured model considers a transmission worthwhile. Save during AI replay writes `data/derived-session.json`, leaving the original untouched. To replay that derived file, explicitly copy it to `session.json` after backing up the original. Recordings and audio remain local and are gitignored; capture is limited to one hour. Replay currently runs at recorded speed.

The zoomable map displays source-derived runway pavement polygons and displaced
thresholds, bundled for offline use and preserved in new recordings. These outlines
were compared with aerial imagery; they are approximate rectangles, not extracted
pavement boundaries. Aircraft taxi uses the fictional route with
`SHADOW_TAXI_DEMO=1` or the short traced K1 route with `SHADOW_TAXI_DEMO=traced`.

The provider-neutral pavement tool, experimental offline airport graph, and source
adapters are documented in [airport data experiments](docs/airport-data.md). The
reviewed graph drives the optional C12 departure and A4 return routes.

## Sources and configuration

- KPDX runway geometry is derived from [OurAirports runway data](https://github.com/davidmegginson/ourairports-data/blob/main/runways.csv); see `config/kpdx.toml`.
- OpenSky state vectors are read-only observations. `SHADOW_OPENSKY_CLIENT_ID` and `SHADOW_OPENSKY_CLIENT_SECRET` enable authenticated access. `SHADOW_POLL_SECONDS` sets the polling interval (15–3600 seconds); defaults are 300 seconds anonymously and 30 seconds with credentials. Check [OpenSky documentation](https://openskynetwork.github.io/opensky-api/rest.html) for current limits and terms.
- Optionally set `SHADOW_AERODATABOX_KEY` to populate a separate AeroDataBox airport schedule board, subject to provider subscription and terms. Exact callsign matches to radar tracks are tentative; schedules do not verify aircraft position or runway occupancy.
- `SHADOW_DATA_DIR` changes the local recording directory and `SHADOW_LISTEN` changes the bind address. The server has **no authentication**; it defaults to loopback. For remote use, prefer an SSH tunnel. A non-loopback bind requires `SHADOW_ALLOW_REMOTE=1` and appropriate network access controls.

Positions can be missing or stale, and flight phases are simple inferences. Observed and scripted aircraft do not react to fictional instructions; the separate toy simulation supports heading changes. Runway occupancy is not observed. There is no collision simulation or controller benchmark. Model output and TTS can fail; no speech is substituted when they do.

## Reusable simulation core

The standalone [`shadow-sim-core`](crates/sim-core) crate accepts domain-defined state, actions, and transitions. It provides logical time ordering, exclusive resource ownership, scheduling, and accepted-action replay. Start with the [integration guide](docs/simulation-core.md) or run `cargo run -p shadow-sim-core --example workshop`. The existing departure engine uses this core; multi-aircraft contention runs as a scripted experiment with a local timeline inspector.

## Two-flight coordination experiment

Run `cargo run --example airport_schedule -- --output /tmp/two-flight-run.json`
for a synthetic two-flight schedule with stand and runway contention, timed
movement, explicit clearance waits and a replayable action journal. Replay it
with `cargo run --example airport_schedule -- --replay /tmp/two-flight-run.json`.
Both flights park after waiting for shared resources. Inspect the run locally with
`SHADOW_TELEMETRY=operations cargo run --bin shadow-tower`, then open
`http://127.0.0.1:8080` for playback, resource ownership, held clearances and a
downloadable journal. This is a scripted baseline; the public map still runs one
aircraft. See [the experiment guide](docs/two-flight-schedule.md).

To compare a model controller with that baseline, configure `SHADOW_LLM_ENDPOINT`,
`SHADOW_LLM_MODEL` and `SHADOW_LLM_KEY`, then run
`cargo run --example airport_agent -- --output /tmp/two-flight-agent.json --max-calls 16`.
The report retains both replayable journals, completion/wait metrics and model
exchanges. The engine enforces ownership for both controllers. This makes real
provider calls; [benchmark details](docs/two-flight-schedule.md#agent-versus-baseline-benchmark)
cover limits, offline tests and incomplete runs.

For two aircraft on the airport map, run
`SHADOW_TELEMETRY=operations-map SHADOW_LISTEN=127.0.0.1:8098 cargo run --bin shadow-tower`.
This plays a verified schedule along C12/C14 routes. To generate and load agent
decisions using the route-derived timings, see [mapped playback](docs/two-flight-schedule.md#two-flights-on-the-airport-map).

For fresh multi-flight decisions on the map, configure the model provider and use
`SHADOW_TELEMETRY=operations-live SHADOW_LISTEN=127.0.0.1:8099 SHADOW_MAP_RUN_DIR=/tmp/shadow-live-001 target/debug/shadow-tower`.
This starts one bounded paid run shared by all viewers. The output directory must
be new. See [live controller behavior and evidence](docs/two-flight-schedule.md#live-two-flight-controller).

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build
python3 tests/mock_cockpit.py
python3 tests/mock_departure.py
python3 tests/mock_altitude.py
python3 tests/mock_overlap.py
python3 tests/mock_scenario.py
python3 tests/mock_simulation.py
python3 tests/mock_session.py
python3 tests/mock_opensky.py
python3 tests/mock_openrouter_tts.py
```

The integration fixtures use local loopback HTTP servers, a scripted model, and a mock speech executable; they do not make paid API calls. See [current implementation](docs/current-implementation.md) for data flow and limitations.

## License

Project code is licensed under [MIT](LICENSE). Third-party dependencies and bundled source data retain their own licenses; see the source attribution in [airport data notes](docs/airport-data.md).

### Opt-in live model round-trip test

`tools/test_live_roundtrip.py` runs one isolated C12 round trip with model-driven
ground, tower, and pilot decisions. It disables scripted controllers, speech,
and automatic turnaround, and stops the process after parking or failure.
Set `SHADOW_LLM_ENDPOINT`, `SHADOW_LLM_MODEL`, and `SHADOW_LLM_KEY` in the process
environment using your local credential mechanism, then run:

```sh
cargo build --locked
python3 tools/test_live_roundtrip.py --output /tmp/shadow-live-check
```

The output directory must not exist. It contains the SQLite history, final state,
flight events, model prompts/replies, provider usage/cost fields when supplied,
and server logs. No credential is written to the artifacts. The test defaults to a 1,024-token completion allowance (`--max-tokens` changes it),
40 provider requests and a ten-minute timeout; it never silently switches models.
Provider HTTP errors stop the run, including free-tier capacity/rate limits.
This test can incur provider charges and is excluded from the offline suite.
A passing run requires model-sourced pushback, taxi, takeoff, landing and taxi-in
clearances and an actual return to the stand. It does not establish general
model reliability or independent route planning.

Results and context measurements: [live model checks](docs/live-model-tests.md).

Departure agents receive compact flight intent, route IDs/names, current aircraft
state and permission boundaries. Dense movement geometry and rendering trails
remain in the simulator. Controller calls occur only while a modeled permission
is needed; held/invalid requests can retry, and initial climb triggers one cockpit
reaction. The fixed-route flight does not query the tower repeatedly after
clearance. Run `python3 tests/mock_model_economy.py` for the offline full-loop
call-count regression. See the live model checks above for measured savings.
