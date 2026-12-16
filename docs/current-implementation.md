Airport and scenario selection for the round-trip engine now comes from a
validated package; see [airport packages](airport-packages.md). PDX remains the
default example. Runtime packages change geometry, elevation and operational
names without engine edits. Legacy synthetic/arrival demos remain bundled fixtures.

# Current implementation

This document includes the chronological development of legacy single-flight
modes as well as newer operations modes. Statements about the original server's
missing headless kernel or multi-flight lifecycle apply to that legacy path, not
to the whole repository today. For the current cross-module inventory, see the
[foundation audit](foundation-audit.md); for the newest runnable path, see
[live rolling operations](live-rolling-operations.md).

The headless [opposing-taxi experiment](opposing-taxi.md) now detects circular
waits and accepts a configured escape route without changing occupied geometry.
Its two-aircraft baseline deadlocks at tick 7; its passing-bay policy completes at
tick 44. Both action/event streams and frames replay exactly. This is a discrete
section experiment; live rolling rerouting remains unimplemented.

The standalone [surface section tracker](surface-tracker.md) now supports
per-section reservations and occupancy, OpenAP aircraft dimensions, atomic
conflict rejection, and trailing-clearance release. Its configured intersection
exercise and tests run headlessly. The opt-in `kpdx-segmented-flight.json` map
configuration derives shared spatial sections from the actual routes and enforces
them during scripted movement, including concurrent taxiing and replayable claim
changes. Live operations now support both coarse and segmented reservations.
The [operational graph](operational-graph.md) derives route relationships and
clearance endpoints from those plans. Its pure assessment query powers scripted
preflight and map blockage explanations, with read-only graph/history endpoints.
Bounded CLI graph-controller trials now feed these observations to Particle; the
first recorded trial matched the stronger scripted baseline at tick 1931. The
segmented live server now supports incremental durable publication and scripted
or model controllers; see [live rolling operations](live-rolling-operations.md).

This document records existing functionality. See [vision](vision.md), [target architecture](architecture.md), and [roadmap](roadmap.md) for intended direction.

Shadow Tower is one Rust process. Domain structures in `domain` describe observations, inferred aircraft state, airport geometry, transmissions, and snapshots; they do not depend on the web framework or a provider. `opensky` and `schedule` isolate external data, and `traffic` maintains tracks and derives simple phase changes. Observations are retained as observations, not changed by fictional radio.

The server polls traffic independently of the radio worker. A bounded queue periodically passes a traffic snapshot and recent conversation to an OpenAI-compatible model adapter, which decides whether to speak and selects an observed aircraft. The controller can stay silent; when it speaks, a second model call generates the pilot response. Responses must reference the relevant callsign and pass validation. Optional Piper or OpenRouter speech synthesis happens in the radio worker; the browser queues completed WAV or MP3 files in order. Neither slow inference nor TTS blocks traffic ingestion. HTMX serves controls, SSE carries snapshots, and Canvas draws aircraft and interpolated motion.

A local recording stores snapshots with aircraft, inferred state, schedule board, and radio audio references. Exact replay emits the recorded snapshots without querying models or traffic services. AI replay uses the recorded aircraft positions and generates a separate stream of new radio, without changing the input recording. The audio files are separate local artifacts, so keep the `audio` directory alongside the recording when moving it. AI replay timing and output depend on model and TTS latency; it is not deterministic generation. Exact replay preserves recorded ordering, but playback speed is currently fixed.

Live traffic data can be stale, incomplete, or inaccurate. Arrival/departure labels are heuristics and schedule matches are tentative. The controllable-arrival mode has a simple in-memory heading and movement model; it is not a realistic flight dynamics or safety simulator. Real movement is never treated as a response to fictional instructions. A meaningful controller benchmark would need richer controlled simulation and measurable outcomes. The local server lacks authentication and must not be exposed without independent access controls.

## Simulated flight persistence

Each controllable arrival gets a UUID, an independent SQLite flight row, and an ordered event history. State checkpoints and event writes run through a storage module on Tokio's blocking pool, serialized through a connection. Each heading assignment and its event are committed in one transaction before the simulated flight changes. Controller and pilot transmissions are recorded separately before display. A failed write pauses simulated movement. The database records simulated flights only; OpenSky observations remain separate immutable observations.

History is durable across restarts, but the runtime does not yet resume an old flight or record every position as an event. A restart creates a new flight. The database does not replace session recordings for replay, and event timestamps currently use simulation ticks rather than a wall-clock time. Additional work is needed for broader flight lifecycles, recovery, data retention, real-world validation, and any safety-critical use.

## Shared world and departure pilot

The in-process `World` owns the airport geometry, traffic tracker, schedule, active simulated arrivals, and departure runway/flight state. The existing lock serializes updates, and the UI and controller derive their snapshots from that state. This is an initial consolidation: historical observations, simulation engines, and recording still have separate responsibilities, and a process restart starts a new flight rather than recovering a running world.

Each departure creates a fresh pilot identity in the same database transaction as the flight; the ID is stored in the `flight_created` event. Its flight-scoped radio history is maintained in the world and the radio events are persisted in the flight history. The controller request receives the airport-wide traffic view; the pilot request receives its own aircraft, its identity, runway status, and only its flight's recent radio. Aircraft and event content remain untrusted model input. At initial climb, the departure can enqueue one cockpit reaction to a separate bounded worker. It receives only that flight’s pilot identity, aircraft state, and flight-scoped history; the resulting line is stored as a `cockpit_transmission` event and never added to tower radio or controller context. The worker uses the pilot voice without radio effects. Snapshots preserve the separate cockpit channel for exact replay. There is no multi-person cockpit conversation or independent scheduled behavior yet. Arrival-mode pilots do not yet have durable individual identities. No model state is assumed to persist between requests.

## Departure scenarios and OpenAP

The departure mode models one aircraft holding for an AI-generated clearance and pilot readback, then following either a scripted trajectory or a deterministic climb from the published `openap-rs` crate. Shadow Tower projects the OpenAP distance along a runway heading and ends the current scene at 1,000 m above its assumed runway elevation. Turns, return, landing, and airport resource conflict resolution are not modeled. An optional `SHADOW_TAXI_DEMO=1` uses a fictional automatic gate-to-runway route; it is not real taxiway geometry and does not model taxi clearance or conflicts. The scenario selector can switch departure types or return to the original session; OpenAP requires a configured external data directory.

Flight creation records trajectory provenance and the requested and resolved aircraft types. This history and recorded snapshots support inspection and playback, but they do not yet provide deterministic action replay, a headless kernel, or a general scenario format.

## Departure transition kernel

`kernel::DepartureState` computes takeoff-clearance proposals and explicitly timed departure steps without model, database, network, or web dependencies. The server persists an accepted clearance or a flight checkpoint before replacing the live state. The kernel returns typed transition events. New departure histories record the step rate and a versioned accepted clearance action; older histories lack those fields. Step events and complete simulation inputs are not yet a durable replay log. The departure step function combines explicit timing with an injected scripted or OpenAP movement adapter without a server. The server still owns the clock and orchestration, and arrival actions are not yet routed through this interface. This is a narrow extraction, not a complete headless simulation or action replay.

The departure scenario also supports a single configured release tick. Before release the flight is listed as scheduled and is not placed on the runway; at release it appears holding for AI clearance. This is not yet a general flight-plan scheduler, taxi model, or gate simulation.

## Airport topology building block

The airport map displays bundled runway pavement polygons at close zoom levels,
including displaced-threshold markings. `config/kpdx-pavement.geojson` is generated
from the provider-neutral input in `config/kpdx-pavement-input.json` by the offline
airport tool. It is display geometry, not a taxi routing model. The airport object
includes the GeoJSON in `/state` and saved recordings; older recordings without
it fall back to runway centerlines. Wide zoom levels also use centerlines for clarity.
No imagery service is called by the demo. `SHADOW_TAXI_DEMO=1` retains the fictional route; `SHADOW_TAXI_DEMO=traced` uses the short aerial-traced K1 approach and lineup described below.

The `topology` library module accepts a versioned, source-independent airport graph with provenance and inferred-edge markers. It validates node and edge references, reports weakly connected components, finds a shortest directed route by geometric length, and can turn that route into the separate constant-speed ground movement model. An offline OpenStreetMap Overpass JSON adapter imports taxiways, taxilanes, runways, and point gates without inferring missing links; a separate example reports connectivity. A separate offline adapter parses FAA AM_Taxiway pavement polygons, but does not convert them into routes. Neither adapter fetches data, models operational constraints, or drives the airport demo; inferred route legs must be inspected explicitly by the caller. The fictional taxi option and the separately reviewed K1 trace remain distinct from these imported graphs.

## Traced K1 taxi experiment

The optional traced route loads bundled `config/kpdx-taxi-trace.json`. It starts
on K1, moves to an estimated hold point, and stays there with runway occupancy
false until the existing takeoff clearance/pilot readback flow accepts an action.
That action releases lineup, reserves the runway, and then begins takeoff from
the lineup endpoint, approximately 65 m along 10L from the source runway end.
This avoids teleporting the aircraft back to the runway origin. The kernel still
rejects clearance while the approach is in progress. Lineup and takeoff use one
combined permission in this simplified model; independent ground clearances,
conflict arbitration, and aircraft turning constraints remain unimplemented.

Flight creation records the full ground-route geometry and provenance instead of
assuming every taxi route is fictional. Recordings retain the displayed trace in
the airport object. Zooming into K1 shows the two route stages and hold point.
This is a short manually reviewed agent trace, not an imported full ground graph
or an automatically segmented taxiway pavement polygon.

The map now pans and zooms continuously, with a scale bar, north indicator and Fit airport control. Bundled OSM building, terminal, apron, gate, jet-bridge and taxiway reference geometry is preserved with recordings. This display context does not change the simulated K1 route. See `airport-data.md` for provenance and reproduction.


## Reviewed C12 ground connection

The offline network inspector constructs the mapped taxiway/taxilane/parking-line
network from shared source node IDs. `config/kpdx-ground-review.json` contains
explicit, source-hash-pinned simulation geometry decisions: a 3.87 m inferred
C12 stand-to-taxilane connector, and a 2.61 m join into the existing traced K1
approach. Applied to a copy of the source bundle, these produce a roughly 954 m
structural route to the reviewed hold point. The prior OSM query target is beyond
that stop point and is not used as the hold destination.

The route has no centerline intersections with the supplied approximate runway
polygons. Aircraft envelopes, pushback, turn constraints and operating permissions
remain unvalidated. The original review route remains a source artifact. `SHADOW_TAXI_DEMO=c12` now uses a derived movement proposal, described below.
`SHADOW_TAXI_DEMO=traced` retains the short K1 scenario.
See `airport-data.md` for evidence and commands.


## C12 departure movement

`SHADOW_TAXI_DEMO=c12` loads `config/kpdx-c12-departure.json`: a proposed curved
pushback, ten-second tug-disconnect pause, rounded forward taxi path and existing
K1 lineup. Initial stand wait is five seconds. Pushback moves at 1.5 m/s with
heading opposite travel; taxi and lineup move at 4 m/s. Clearance readiness includes
all preceding stages. Runway occupancy remains clear until accepted clearance
starts lineup. The route still ends in the original takeoff/climb sequence.

The generated proposal preserves the structural source path and reviews, but
introduces geometric maneuver assumptions. It removes a false source hairpin via
a separately reviewed 0.55 m apron connection, suppresses movement vertices less
than 3 m apart, and rounds taxi corners. It does not validate aircraft envelopes,
actual steering limits, acceleration, pushback procedures, or ground conflicts.

The active bundle appears in the airport display and is saved with recordings and
flight creation provenance. Existing fictional and short K1 options are unchanged.


## Persisted C12 ground permissions

The C12 movement clock now waits for separate pushback and taxi permissions.
`clearance::State` holds the accepted ticks; the departure kernel's takeoff
readiness is set only after taxi is accepted. The aircraft can wait indefinitely
at the stand or after tug disconnect. Taxi permission stops at K1 and does not
authorize runway entry.

Ground radio is a typed exchange: simulator-generated pilot request, model
approve/hold, and model readback/unable. IDs, callsign, action, route and role must
match. Canonical radio wording comes from the assigned route. The optional
`SHADOW_GROUND_CONTROLLER=scripted` baseline makes the same decisions without a
model and is labeled in the UI and persisted decision source.

Schema version 3 adds `ground_decisions`. Each transition updates its latest state
and appends a `ground_decision_*` flight event in one transaction. Accepted results
include ground-state ticks and departure readiness; related radio events carry
`ground_decision_id`. The simulator applies permission only after the transaction
commits. Invalid transitions are rejected; storage failures pause movement.
Generation/flight checks discard model responses from reset flights.

History survives restart, but automatic state restoration is not implemented.
Restart creates a new flight; unfinished decisions from a crash remain historical
records. Recordings retain radio and route provenance; SQLite retains decision
history. This does not yet implement traffic conflict resolution or an MCP interface.

`python3 tests/mock_ground_control.py` exercises held requests, invalid readbacks,
transaction failure, correlated event ordering, reset during a model request and
a complete departure using a local mock model.


## Shared departure flight plan

`flight_plan::FlightPlan` captures scenario intent independently of permissions.
Schema version 4 adds nullable JSON `flights.flight_plan`. Departure creation saves
the plan and appends `flight_plan_created` in the same transaction as the flight.
Historical rows remain null, without inferred retroactive plans. Each new flight,
including reset, gets a unique plan ID with revision 1; plan editing is not implemented.

The active world and queued radio jobs retain the committed plan. Ground, tower
and departure-pilot contexts carry it. Ground decisions record plan ID/revision,
and acceptance checks their identity and assigned route against the active plan.
Snapshots and recordings carry the optional plan; replay preserves recorded intent.
The traffic detail panel displays its intent and explicit execution scope. `/flights` exposes persisted plans, including after a server restart.

The initial plan uses the configured departure timing and ground-route provenance.
C12 is identified only for the C12 movement bundle; other scenarios do not invent
a stand. KPDX-to-KPDX is a fictional local-circuit intention, not a filed real-world
flight plan. Optional circuit execution reaches return entry; landing remains unimplemented. No published navigation fixes or
procedures are assigned. Existing clearance and release gates remain authoritative.


## Scheduled release and actual movement

`flight_plan::Progress` projects the first observed pushing-back, taxiing,
takeoff-roll, initial-climb and completion phase ticks. Live progress advances only
after `departure_tick` commits, uses the same projection as persisted phase-event
history, and clears on flight reset. No schema migration is needed. The endpoint
`/flights/{id}/progress` reconstructs progress from all departure-phase events;
it does not inherit the general history endpoint's 1,000-event limit. Existing
flights without these events return empty milestones; unknown flight IDs return 404.

Snapshots and recordings include optional progress. Old recordings omit it and
remain readable; replay uses recorded milestones, never current flight progress.
The lower schedule panel displays planned release and observed actuals in simulated
HH:MM:SS using the plan's seconds-per-tick scale. The compact sidebar is unchanged.
Clearance acceptance, takeoff-roll start and initial climb remain distinct concepts.
Times have simulation-step precision; no guessed timestamps fill unobserved phases.


## Fictional local circuit route proposal

The scripted C12 flight plan includes `config/kpdx-local-circuit.json`, generated
reproducibly by `python3 tools/airports/pdx/build_local_circuit.py`. It records six
SIM-prefixed waypoints with coordinates, MSL altitude targets and outgoing-leg
horizontal speed, plus SHA-256 hashes of the runway config and C12 movement bundle.
The first point matches the existing scripted C12 departure endpoint at 560 m MSL;
the last is a fictional final-entry point west of runway 10L. There is no landing
segment. This is fictional geometry, not a published procedure. Movement is enabled only by the explicit circuit option described below.

`shadow_tower::air_route::AirRouteSpec` is a provider-independent versioned route
schema with validation and a deterministic, piecewise-linear sampler. It validates
coordinates, IDs, speed, altitude, leg separation and elapsed time; interpolation
preserves waypoint positions and altitude. Dateline-crossing legs are unsupported.
Optional quadratic corner rounding uses a maximum trim capped at 45% of each
adjacent leg, resolved into 64 segments per corner. Terrain, airspace and aircraft
performance checks remain unimplemented. Rounded geometry is illustrative, not
a bank-angle or flight-dynamics model.

Only scripted C12 plans attach this proposal. Other variants, including OpenAP,
retain their own departure-only scope. The plan and its route persist together,
appear in controller context, and remain in saved recordings. Older plans default
to no airborne route. A lower-panel button toggles the dashed map preview and fits
its bounds; flight details list the waypoint names and target altitudes. The
sidebar remains a basic traffic list.


## Optional circuit execution and deterministic tower

`SHADOW_CIRCUIT=1` enables circuit execution only for scripted C12 flights, and is
persisted as `flight_plan.circuit_enabled`. Unsupported departure combinations are
rejected during plan creation. The generated v2 route retains the original six
intent waypoints, with `turn_trim_m=1500`; the headless sampler rounds fly-by corners.
The map draws those same quadratic curves. Route endpoints remain unchanged.

After a persisted departure-complete phase, `circuit::extend` samples the route
from that tick, preserving the handoff position and altitude. The start tick is
committed to live state only after the phase/observation transaction succeeds.
Circuit frames remain airborne and do not occupy the runway. At the final waypoint,
phase becomes `return entry reached` and the simulation pauses. Start cannot advance
past that boundary; no approach, landing or arrival taxi is implemented. Reset
clears the circuit clock and milestones. Recordings retain route intent, execution
scope and phase history; automatic process-restart resumption remains unimplemented.

`SHADOW_TOWER_CONTROLLER=scripted` provides a deterministic takeoff instruction and
pilot readback through the existing publication, generation checks, kernel gate
and acceptance transaction. It is explicitly labeled and records
`controller=scripted_baseline` in the accepted event, alongside the authorized
circuit route ID when applicable. Ground approval remains separately configured.
Model tower/pilot exchanges must mention the circuit when it is enabled; neither
controller can authorize approach or landing through this action.

`tests/mock_circuit.py` exercises the model-free full sequence, pause/resume,
return-entry stop, radio-before-acceptance ordering, persisted milestones,
recordings, replay, reset and unsupported-scenario rejection. The departure-only
fixture explicitly clears circuit/tower overrides to preserve its existing checks.


## Optional clearance-gated landing

`SHADOW_LANDING=1` requires `SHADOW_CIRCUIT=1` and the scripted C12 scenario. A
versioned `landing::Plan` is embedded in the flight plan: circuit endpoint, runway
10L touchdown at 15% of configured length, rollout stop at 70%, entry and touchdown
speeds, and explicit geometric assumptions. Cubic profiles connect position,
altitude and speed; durations round up to the configured simulation step so
`touchdown` is observed even at a 15-second step. Touchdown speed is 60 m/s; final
speed is zero at 10 m MSL. These are illustrative profiles, not performance data.

At return entry the phase becomes `awaiting landing clearance`. The simulation
clock holds there while radio requests can run; this does not model an airborne
holding pattern. A validated request/approval/readback acceptance commits before
`landing_cleared_at` is applied. The runway is reserved at acceptance and remains
occupied after touchdown and at the final stop. `final approach`, `touchdown`,
`landing roll` and `landing complete` are persisted phases. Simulation pauses at
landing completion; Start cannot taxi the aircraft off the runway.

The typed decision module is now `clearance`, with pushback, taxi and land actions.
Schema v5 renames `ground_decisions` to `movement_decisions`, preserving existing
rows and immutable ground events. Landing uses `landing_decision_*` lifecycle
events, and radio events link via `landing_decision_id`; existing ground event and
radio keys remain compatible. Both controller implementations use the same
flight/plan/route/role checks and acceptance transaction. Landing uses the tower
policy, not the ground policy. Reset, stale response and storage-failure rules
apply equally. Landing's canonical radio cannot invent another runway or route.

Approach/touchdown/rollout timestamps appear in the lower schedule panel and saved
recordings, and reconstruct from phase events through the progress endpoint. The
map preview adds approach and rollout geometry. Arrival filtering includes landing
phases while the sidebar remains a compact list. Circuit-only runs retain their
pre-approach stopping boundary. Runway exit, stand return, go-arounds, multi-aircraft
conflict handling and restart resumption remain unimplemented.


Landing replay exposed a float parsing round-trip discrepancy in a touchdown
coordinate. `serde_json` now enables `float_roundtrip`, and a landing-plan unit
assertion requires exact serialize/deserialize equality. This preserves the saved
plan rather than accepting approximate equality in the replay test.

Circuit fly-by markers are displayed at the quadratic curve midpoint rather than
at the original sharp-corner control point. Plan source coordinates remain intact;
only the marker/label placement follows the rounded path.

### Optional arrival taxi and round trip

Add `SHADOW_ARRIVAL_TAXI=1` to the C12 circuit and landing configuration:

```sh
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=c12 \
SHADOW_CIRCUIT=1 SHADOW_LANDING=1 SHADOW_ARRIVAL_TAXI=1 \
SHADOW_GROUND_CONTROLLER=scripted SHADOW_TOWER_CONTROLLER=scripted \
cargo run
```

After rollout, the simulation clock holds on runway 10L while the pilot requests
the assigned A4 exit and taxi to C12. A separate `taxi_in` decision binds the
flight, plan revision and arrival route. The ground policy approves or holds;
the pilot must read it back and acceptance must commit before movement starts.
This combined exit/taxi permission is a simplified simulation protocol.

Runway occupancy remains set through the exit. The later taxi portion clears
occupancy and records `runway_vacated_tick`; reaching C12 records `parked_tick`
and pauses with zero speed. Reset creates a new flight. Recordings retain the
arrival route, decisions and progress. Landing-only and circuit-only modes keep
their existing terminal behavior. The arrival plan uses an earlier illustrative
rollout stop so the aircraft can exit forward via A4.

Validation: `python3 tests/mock_arrival_taxi.py` exercises held permission,
invalid readback, acceptance-write failure, exit occupancy, taxi, pause,
parking, replay and reset. `TEST_ARRIVAL_TAXI=1 python3 tests/mock_circuit.py`
checks the complete scripted round trip.


### Public viewing

`SHADOW_VIEW_ONLY=1` removes shared simulation controls from the page and rejects
all control POSTs with 403. Map, local audio, transcripts, live SSE updates and
flight history remain available. The server's automatic turnaround still creates
new flights. This is an instance-wide viewing mode, not an authentication system.
The default local-development mode retains the existing controls.

### Headless multi-flight resource coordination

`operations::AirportModel` now supports synthetic multi-flight schedules with
five permission stages per flight, timed movement, shared runway/surface
ownership and stand occupancy/reservation. Its scripted policy completes the
bundled two-flight fixture with explicit stand and runway waits. Journals retain
both accepted actions and resource-blocked requests; replay verifies both.
Incomplete schedules remain incomplete. This model runs through the existing
simulation core and is tested independently of model providers or the web server.
The local `SHADOW_TELEMETRY=operations` inspector provides browser playback,
resource ownership, phase timelines, filtered decisions and journal download.
It verifies replay at startup and serves immutable checkpoints without starting
the live world or model workers. See [two-flight scheduling](two-flight-schedule.md)
for commands and constraints.
The live PDX world still has one departure flight; geometric movement, model
jobs and SQLite integration for multiple flights remain future work.

The separate `airport_agent` CLI now compares a model-controlled resource schedule
with the scripted baseline. It exposes pending request indices and authoritative
state, validates each selected request through `AirportModel`, and saves model
exchanges plus both replay-verified journals. Calls and logical time are bounded;
invalid/provider replies stop incomplete without scripted fallback. This does not
connect the multi-flight model to the live geographic world. The first Particle-1
run completed both flights at tick 44 with the baseline's 10 resolved wait ticks,
while avoiding its three resource-blocked requests.


### Local mapped multi-flight playback

`SHADOW_TELEMETRY=operations-map` now plays two independently sampled aircraft on
the existing airport canvas. The operations journal drives per-flight phases;
route-derived durations align stand/surface/runway ownership with movement stage
completion. A C14 route proposal supplements C12, and a new Particle benchmark
run using those durations can be loaded with `SHADOW_MAP_JOURNAL`. This is recorded
agent or scripted playback, not live multi-flight model orchestration or a public
deployment. Airborne waiting still freezes at the circuit endpoint; shared ground
ownership is a single surface resource. See [mapped playback](two-flight-schedule.md#two-flights-on-the-airport-map).


### Live multi-flight decisions on the local map

`operations-live` adds a single server-owned controller run over the mapped
scenario, using the benchmark's unchanged prompt and validation. The clock pauses
for model replies and paces movement between decisions. The server publishes
committed checkpoints to all viewers; reads cannot create jobs or seek the live
clock. Unique run directories, atomic synced checkpoints and bounded calls keep
run identity and evidence explicit. Provider/validation/storage failures stop
incomplete without fallback. Completed artifacts can be loaded in the recorded
map for review. This local mode has not replaced the public single-flight service.

### Six-stand departure preview

The opt-in `config/kpdx-multi-stand-departures.json` scenario adds departures
from C10, C16, C18 and C20 alongside C12/C14. Each has a stand-specific pushback
and a connector to the existing taxi-out route, followed by the configured
published departure and 3 NM handoff. Run it with:

```sh
SHADOW_TELEMETRY=operations-map SHADOW_MAP_CONFIG=config/kpdx-multi-stand-departures.json SHADOW_LISTEN=127.0.0.1:8105 cargo run --release
```

Assignments may opt into `spawn_on_release`: a scheduled flight has no physical
occupancy until its release time and both its stand and initial surface footprint
are free. Each advance retries ready flights in flight-ID order, atomically
acquiring both resources. Blocked spawns remain scheduled, with a null traffic
pose and no map aircraft. Existing scenarios retain their tick-zero aircraft.
This permits conservative adjacent-stand reservations without weakening
aircraft dimensions or margins; it does not model how an aircraft arrived at
the stand, turnaround, or airline scheduling.

All six departures finish at tick 1833 under the resource-aware scripted
controller, with exact journal replay. This is a local recorded demonstration,
not a six-aircraft live model result. The four new stands are departure-only.
Their connectors are simulation proposals reviewed against historical Oregon
imagery and pinned OSM geometry, with runway/building centerline checks; these
are not surveyed routes or full aircraft-envelope clearance checks.
Regenerate them using `python3 tools/airports/pdx/build_stand_departures.py`;
source hashes, selected features and review bounds live in
`config/kpdx-stand-expansion.json`.

### One inbound aircraft mixed with six departures

The opt-in `config/kpdx-mixed-traffic.json` adds INBOUND_1 to the six-stand
departure scenario. It spawns airborne at tick 250, reaches its holding/approach
entry 100 seconds later, and flies a continuous circular hold while waiting.
The configuration in `config/kpdx-inbound-hold.json` defines speed, altitude,
entry heading, inbound duration, loop period and turn direction. The entry is
an illustrative point about 6 NM before the configured touchdown point, aligned
with the runway. This is a synthetic approach and circular waiting loop, not
execution of the catalogued RNAV approach or a published racetrack hold.

The controller can choose Land or Hold for the arrival, at most one request per
flight in a response. Hold preserves position and loop timing. With no clearance,
the simulator continues holding automatically. Landing requires the runway,
destination stand and complete runway-exit/taxi-in route to be available,
acquired atomically. A mid-loop clearance reserves them immediately and waits
until the next entry crossing before beginning final approach. This conservative
reservation prevents landing into a blocked exit, but can leave the runway
reserved while the aircraft completes the loop.

Inbound flights acquire no origin stand or ground footprint at spawn. The older
adapter's origin/duration fields remain internal compatibility placeholders;
the aircraft is displayed with its destination, not a fictitious stand origin.
The graph connects its inbound boundary, holding entry, hold loop, landing
movement and taxi route. Playback exposes the actual airborne edge and holding
progress. The Flight routes toggle shows inbound, holding and final geometry.

Holding position and heading are continuous, with a configured constant speed
and bank bounded to 30 degrees. Bank transitions are instantaneous; wind,
aircraft performance, hold-entry procedures, missed approaches, go-arounds and
airborne separation remain unmodeled. The mapped adapter accepts only one
independent inbound aircraft for this first slice. No new arrival ground routes
were invented: it uses the existing C12 taxi-in path.

The scripted fixture completes at tick 2326, with six departed and one parked.
Controller observation schema `airport_graph_v3` omits diagnostic example cell
IDs from relationship and blocker lists, retaining all relationship links,
counts, owners and other resources. Full graph/clearance APIs retain those IDs.
The 64 KiB input limit remains unchanged.

### Offline mixed-traffic regression suite

`examples/mixed_traffic_suite.rs` runs the exported mapped scenario through the
same bounded graph-controller interface with a deterministic first-available
request policy. It makes no provider calls. The cases in
`config/benchmarks/mixed-traffic-suite.json` vary only release times and whether
a departure is already physically parked before release:

- An early arrival must hold and eventually park.
- The original busy arrival must encounter a runway blocker and eventually park.
- A late arrival must park without flying a holding lap.
- C12 occupied beyond the test horizon must block landing; the arrival must remain
  holding and the run must finish explicitly incomplete.

The horizon and call budget are configuration, and expected outcomes stay in
the evaluator rather than controller observations. Each case saves its derived
scenario, full benchmark (including observations and all three replay-verified
journals), and a summary with actual holding duration, landing/approach times,
blockers, completion, rejected requests and observation size. Hold acknowledgments
are counted separately from movement clearances.

```sh
cargo build --release --bin shadow-tower --example mixed_traffic_suite
SHADOW_MAP_CONFIG=config/kpdx-mixed-traffic.json SHADOW_MAP_EXPORT=/tmp/mixed-scenario.json target/release/shadow-tower
target/release/examples/mixed_traffic_suite --scenario /tmp/mixed-scenario.json --output /tmp/mixed-suite
```

Export/output paths must be new. This is a headless correctness suite, not another
map dashboard or evidence of model reliability. The first-available policy
submits one request per decision, so it can postpone other available movements
until the next decision opportunity. Performance need not match the scripted
resource-aware baseline or the recorded Particle run.

The 2026-12-08 run passed all four cases, with byte-identical benchmark artifacts
across two executions:

| Case | Arrival outcome | Actual holding | Final tick |
| --- | --- | ---: | ---: |
| Early arrival | Parked | 1,620 s | 2,436 |
| Busy arrival | Parked | 1,440 s | 2,506 |
| Late arrival | Parked | 0 s | 2,816 |
| C12 occupied beyond horizon | Still holding; incomplete as expected | 3,400 s | 3,500 |

All cases had zero rejected requests, stayed below the 64 KiB observation cap,
and replay-verified all three journals. The busy case's offline policy finished
180 seconds later than the resource-aware baseline: it missed an approach-entry
opportunity and required another loop. This is a measured policy difference,
not a failing safety/completion check or a model result. The suite also checks
that this case actually observes a runway blocker and that the occupied case
observes C12 ownership as a landing blocker.

Sanitized results:
`docs/benchmark-results/2026-12-08-mixed-arrival-offline-suite.json`.
Raw evidence:
`~/.local/share/shadow-tower/benchmarks/mixed-arrival-suite-20261208-verified/`.
The CLI was also checked for unknown flight references and refusal to overwrite
an existing artifact directory.

The suite now also includes `destination-reopens`: C12 starts physically
occupied, its departure is released at tick 900, and the arrival must recover
from holding and park before the horizon. The evaluator requires the specified
occupant's stand-release event to occur no later than landing clearance, in
addition to observing the stand as a blocker.

Run one case with `--case destination-reopens`. Unknown case IDs fail before
creating output artifacts. The expected release ordering is evaluation metadata
and is not supplied to the controller.

The recovery case passed with both the offline policy and one capped Particle
trial on 2026-12-08. C12 was released at tick 967. Particle first observed landing
as allowed and issued clearance at tick 1586; the arrival finished its current
hold loop, began final approach at 1720, and parked at 2436. Between stand release
and landing clearance, ground/runway resource checks continued to constrain the
arrival. Stand availability alone is insufficient.

Particle completed all six departures and one arrival with zero rejected
requests. Its final tick (2436) and total resolved wait (3997 ticks) matched the
resource-aware baseline. Its 42 accepted clearances include 22 Hold acknowledgments
and 20 movement clearances. The run used 38 of 64 allowed calls, cost $0.03902346,
and reached a maximum observation size of 61,776 bytes. All three journals were
replay-verified. This is one successful integration trial, not a reliability rate.
The offline policy cleared landing at 1583 and reached the same approach/parking
times, with 3844 resolved wait ticks across flights.

Sanitized evidence:
`docs/benchmark-results/2026-12-08-destination-reopens-offline.json` and
`docs/benchmark-results/2026-12-08-destination-reopens-particle.json`.
Full local artifacts, source patch and model input metadata:
`~/.local/share/shadow-tower/benchmarks/destination-reopens-20261208/`.

### Repeated model evaluation

`mixed_traffic_suite` now accepts `--controller model` and `--repeats 1..10`.
The default remains the offline first-available policy, with one trial per case;
it does not load provider settings or contact a model. Model mode uses the same
`SHADOW_LLM_ENDPOINT`, `SHADOW_LLM_MODEL`, `SHADOW_LLM_KEY` and optional
`SHADOW_LLM_MAX_TOKENS` settings as `airport_agent`.

For example, with provider settings already supplied in the environment:

```sh
target/release/examples/mixed_traffic_suite \
  --scenario /tmp/mixed-scenario.json \
  --controller model --case destination-reopens --repeats 2 \
  --output /tmp/recovery-model-trials
```

Each repetition starts from the same scenario with a fresh benchmark run and
provider audit. The prompt and temperature remain fixed; there is no feedback
from previous trials and no expected-outcome metadata in model observations.
Temperature zero does not guarantee identical provider responses.

The output directory must be new. Configuration and scenario validation happen
before provider calls. `run-config.json` records the suite, selected case,
repetition count, model settings and maximum total call count. The per-trial call
cap remains the suite's `max_calls`, so the example above allows at most 128 calls.
There is no automatic retry or scripted fallback for a failed model reply.

With multiple repeats, artifacts use names such as
`destination-reopens.run-1.json` (benchmark and three verified journals),
`.provider.json` (provider responses), and `.summary.json` (evaluation).
Each trial's summary is saved immediately; `summary.json` collects all rows when
the suite finishes. A failed evaluation produces a nonzero exit after saving its
evidence. An intentionally unfinished occupied-stand case can pass only if it
meets its expected holding outcome; provider errors and call-limit stops fail.

Summaries include model identity, repetition number and summed provider-reported
cost. Cost is null if a response lacks cost data or no response was recorded;
it is not an estimate. Local provider artifacts can contain model reasoning and
should stay with the raw benchmark evidence rather than being published wholesale.

`python3 tests/mock_mixed_traffic_suite.py EXPORTED_SCENARIO.json` exercises all
five cases twice through a local HTTP provider, checks fresh-run determinism for
that mock policy, and checks offline isolation, expectation exclusion, malformed
reply evidence, cost reporting and refusal to overwrite existing output.

Two fresh Particle recovery trials on 2026-12-09 passed with the same instruction
hash as the original trial. Both completed six departures and parked the arrival,
with zero rejected requests and 20 movement clearances:

| Trial | Calls | Landing clearance | Final approach | Parked / final tick | Resolved wait ticks |
| --- | ---: | ---: | ---: | ---: | ---: |
| Resource-aware baseline | — | — | — | 2436 | 3997 |
| Particle repeat 1 | 38 | 1586 | 1720 | 2436 | 3997 |
| Particle repeat 2 | 40 | 1776 | 1900 | 2616 | 3884 |

The second repeat could have cleared landing at 1586 but chose to keep the
arrival holding and prioritize C10's departure. It cleared that departure for
takeoff at 1684; the runway became available again at 1776. The arrival then
finished its current loop before approaching at 1900. This added one 180-second
lap compared with the baseline, while reducing summed recorded clearance wait by
113 ticks. Completion time and total clearance waiting are different objectives;
this does not establish an optimum or measure fuel use.

The first repeat issued 26 Hold acknowledgments and the second 19; these explain
the different accepted-clearance counts without changing the 20 actual movement
clearances. The two trials used 78 calls and cost $0.07330628 in total. This is two
additional trials on one scenario, not a reliability rate. No movement rules or
controller prompt changed for these runs, and the article's original replay
remains the original trial.

Sanitized results and the decisions made when landing was available:
`docs/benchmark-results/2026-12-09-destination-reopens-repeats.json`.
Raw artifacts and source/binary provenance:
`~/.local/share/shadow-tower/benchmarks/destination-reopens-repeats-20261209/`.
All ten local HTTP mock trials passed, including the intentionally incomplete
occupied-destination case twice; malformed replies stopped with evidence and no
fallback. Release build, formatting and strict workspace Clippy checks passed.

### Two independent arrivals

`config/kpdx-two-arrivals.json` extends the six-departure scenario with two
independently released arrivals. INBOUND_1 is released at tick 250 and parks at
C12; INBOUND_2 is released at tick 310 and parks at C14. Both use assigned routes
and compete for runway 10L and their complete exit/taxi-in resource sets.

The first arrival retains the original 600 m, right-turn synthetic hold. The
second uses `config/kpdx-inbound-hold-outer.json`: its entry is approximately
3 NM farther upstream, its altitude is 900 m, and its circle turns left. These
are configured test geometries, not published holds or an airborne separation
controller. Landing still reserves the runway immediately, including while a
cleared arrival completes its loop. A second arrival cannot land until that
reservation and its required ground resources are available.

The mapped adapter now accepts multiple arrival profiles within its existing
16-flight scenario bound. Each arrival keeps its own inbound/hold/final tracks,
release, destination and replay state. Route overlays include flight identity
so the two holds can be distinguished. The original one-arrival configuration
and its recorded replay remain available.

The two-arrival offline controller test completes all six departures and parks
both arrivals, checks distinct stand ownership, observes one arrival blocking
the other, verifies exclusive arrival runway reservations, and checks position
continuity through both flights' phase changes. The first-available controller
used 55 calls, finished at tick 3355 and peaked at 56,912 observation bytes.
A separate engine test rejects a second same-tick landing request atomically,
without claiming the second destination stand, then verifies eventual completion
and exact replay with the resource-aware controller.

### Compact undirected controller relationships

Two arrivals exceeded the previous model observation limit at tick zero. Model
observations now use `airport_graph_v4`: symmetric movement relationships are
stored once, under the lexicographically smaller movement ID. A relationship
connects that source key and `other_movement`; both endpoints must be inspected
when finding conflicts. Empty adjacency under a movement does not mean it has
no conflicts. The controller instruction and mock HTTP policy use this rule.

No relationships, shared-resource counts, current blockers or clearance checks
are dropped. A regression test reconstructs both directions and checks every
relationship against the full graph. The full diagnostic graph remains symmetric;
only the model view is compacted. The 64 KiB observation cap and benchmark
artifact version 3 are unchanged. The model instruction has changed with this
schema, so new model runs are not exact-prompt repeats of the part 3 trials.

The first two-arrival Particle trial completed at tick 3046, matching the
resource-aware baseline's completion and 8594 resolved wait ticks. It used
46 of 80 allowed calls, made zero rejected requests, and cost $0.04838707.
Its 53 accepted clearances comprise 31 Hold acknowledgments and 22 movement
clearances. Maximum observation size was 56,882 bytes. All three journals
replay-verified.

| Arrival | Holding starts | Landing cleared | Final approach | Runway released | Parked |
| --- | ---: | ---: | ---: | ---: | ---: |
| INBOUND_2 → C14 | 410 | 973 | 1130 | 1477 | 1915 |
| INBOUND_1 → C12 | 350 | 2327 | 2330 | 2597 | 3046 |

INBOUND_2 lands first while INBOUND_1 keeps circling. The arrival reservations
never overlap. This is one successful integration trial; no claim of general
controller reliability or operational airborne separation follows from it.

Sanitized result: `docs/benchmark-results/2026-12-10-two-arrivals-particle.json`.
Raw benchmark, exported scenario and source/binary provenance:
`~/.local/share/shadow-tower/benchmarks/two-arrivals-particle-20261210/`.

Local recorded replay: `http://127.0.0.1:8108`, served by
`shadow-tower-two-arrivals.service`. Use **Flight routes** beneath the map to
fit both holds and the approach/departure routes. Replay uses the saved Particle
journal, with no continuing model calls. The public demo remains unchanged.

`node tests/mapped_two_arrivals.cjs http://127.0.0.1:8108` verified two moving
holds, separate destinations, exclusive arrival runway use, final completion,
route labels, selected-flight details, desktop/mobile layout and autoplay with
no browser exceptions. Screenshots were visually inspected. The release workspace
test suite and strict workspace Clippy checks passed.

### Action-specific controller guidance

Mapped controller observations now include `action_definitions` for their pending
permissions. The externally configured catalog at `config/controller/actions.json`
supplies purpose, use conditions, inputs, effects, constraints and optional
phraseology guidance; `SHADOW_ACTION_CATALOG` overrides its path. A complete
catalog snapshot is retained in benchmark artifacts. Selection still uses request
indices and every action is revalidated by the existing engine.

The six current permissions are bound to their implemented behavior. Follow,
ground hold-position, arbitrary hold-short, resume-taxi and runway-crossing
contracts are documented but explicitly non-executable until their movement
support exists. Config cannot enable them or disguise them as existing actions.
This adds decision guidance, not following-distance physics or taxi queues.
See `docs/controller-actions.md` for action contracts, FAA references and the
boundary between published guidance and simulator assumptions.

Catalog integration validation passed: four catalog tests, seven graph-controller
tests, five legacy benchmark tests, and the eight-flight mapped controller check.
The latter retained 55 calls and final tick 3355 under the same offline policy;
its largest observation grew to 59,967 bytes, below the 65,536-byte limit. Strict
workspace Clippy and formatting checks passed. No new paid model trial was used
to claim a policy improvement, and existing recorded map replays were unchanged.

### Taxi-following pilot foundation

The controller-action chain was merged into local `main` as `1633b65`; subsequent
pilot work is on `feat/taxi-following`. No push or deployment accompanied the merge.

`src/taxi_following.rs` adds a separate deterministic same-lane pilot model using
the existing section tracker and replay core. Its typed instructions support taxi
to a named hold point, following the immediate aircraft ahead, hold-position with
braking, and continue-taxi with the original movement limit retained. It uses
rolling footprint/stopping-distance reservations, not whole-lane ownership.

The configured three-aircraft example moved all three simultaneously, formed a
queue, and advanced the followers automatically when the leader moved again.
Measured spacing stayed at or above the configured 15 m nose-to-tail gap. All
three ended stopped at the runway hold-point queue. The largest forward reservation
was 15 five-metre sections per aircraft. Every accepted record replay-verified.

Five new tests cover queuing, acceleration/braking, stopping limits, atomic
rejection, serialized replay, time-step equivalence and multiple dimensions/braking
settings. The selected catalog, graph, legacy benchmark and surface-tracker suites
also passed: 28 tests total. Release example build, strict workspace Clippy,
formatting and artifact overwrite protection passed.

This is a headless foundation; the six-stand airport still uses its previous taxi
motion. No merges, opposing traffic, runway entry or pushback are implemented in
the pilot model. Catalog capability notes preserve this boundary. Details and
reproduction instructions: `docs/taxi-following.md`.

### Mapped rolling arrivals and departures

The taxi-following foundation now drives mapped departure queues and, through
`config/kpdx-following-arrivals.json`, independent arrivals. Rolling arrivals
reserve the exit corridor before landing, release the runway by actual exit
progress, queue and resume along the assigned taxi-in route, and stop at the
stand. The earlier headless-only description above records the initial slice.
See `docs/taxi-following.md` for current behavior, tests and remaining limits.

### Live rolling operations

`operations-live` now accepts segmented and rolling scenarios, selects the matching
graph instruction, and supports an explicitly scripted controller without a model.
A durable incremental log precedes publication; an incremental replay cursor
avoids rebuilding all past frames. A dedicated simulation worker keeps HTTP reads
responsive during baseline generation, disk writes and final verification.
See `docs/live-rolling-operations.md` for execution, recovery and validation.
