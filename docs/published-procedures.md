# Published PDX procedure context

The first route-knowledge slice imports FAA cycle **2612**, effective November 26–December 24, 2026. It supplies real procedure relationships to the controller. The optional departure-only scenario now flies the local departure segment with a bounded geometric executor. The existing return-loop scenario remains separate.

Included:

- LAVAA SEVEN (`LAVAA7`): all four runway branches and PDT/SUNED transitions.
- RNAV (GPS) Y RWY 10L (`R10LY`): HOGUM and PITER feeder branches, common approach and missed approach.
- Resolved terminal/enroute fixes, runway threshold and referenced VORs; ordered legs; magnetic courses; raw altitude/speed/vertical-angle fields; original records and continuations.

This is a departure and an approach, not a STAR or a connected outbound-and-return flight. Connections between branches are never inferred. The fixture contains nine branches and 35 primary legs.

## Sources and reproducibility

FAA CIFP source:
https://aeronav.faa.gov/Upload_313-d/cifp/CIFP_261126.zip

Charts cross-checked:
https://aeronav.faa.gov/d-tpp/2612/00330lavaa.pdf
https://aeronav.faa.gov/d-tpp/2612/00330ry10l.pdf

`tools/airports/pdx/import_procedures.py` consumes the downloaded ZIP offline. It pins the ZIP SHA-256, records the extracted FAACIFP18 digest, and resolves fix namespaces rather than matching names globally. Updating the cycle requires deliberate source review; a different ZIP is rejected instead of being mislabeled as 2612. Per-record cycle fields are the records' revision cycles, not the dataset's effective cycle.

```sh
python3 tools/airports/pdx/import_procedures.py /path/to/CIFP_261126.zip config/procedures/kpdx-2612.json
cargo run --example airport_routes -- config/procedures/kpdx-2612.json
cargo run --example airport_routes -- config/procedures/kpdx-2612.json D/LAVAA7/4/RW10L
cargo run --example airport_routes -- config/procedures/kpdx-2612.json F/R10LY/R/
```

The importer is intentionally a pinned PDX extract, not a general ARINC decoder. Raw source records make omissions inspectable. Chart-level notes supplement leg records; equipment/minima/weather/performance conditions are not comprehensively normalized.

## Runtime integration

`config/kpdx-procedure-context.json` opts the existing mapped scenario into route knowledge. Its procedure-context file names a catalog and assigns departure/approach reference intent to each flight. Paths resolve relative to their containing file. Loading validates the catalog, airport, flight coverage, branch kinds and runway compatibility. The resolved context is embedded in the exported scenario and journal, so replay does not depend on a later catalog file.

The graph controller receives a compact `published_routes` observation with flight assignments, leg order, fix positions, restrictions, implementation status and chart notes. Raw records stay in the catalog; they are not sent to the model. No paid run is necessary to inspect or test this. The mapped server exposes the same context at `/operations/routes`; legacy scenarios return JSON `null`. Selected branches also extend the shared operational graph, and `/operations/traffic?tick=438` reports actual mapped pose separately from reference route intent. See `operational-graph.md`.

```sh
SHADOW_TELEMETRY=operations-map \
SHADOW_MAP_CONFIG=config/kpdx-procedure-context.json \
SHADOW_MAP_EXPORT=/tmp/pdx-procedure-scenario.json \
cargo run --bin shadow-tower
```

All airborne paths in that replay are **still the existing fictional circuit**. The observation explicitly says `reference_intent_only_not_executed`. The imported routes are not offered as executable clearances, and knowing a route does not establish airborne separation.

## Leg semantics and execution boundary

Runway 10L's LAVAA branch begins `VI` (heading to intercept), then `CF` (course to RIVRR), then `TF` legs through COSUG, OKKOR and LAVAA. Neither the initial intercept nor a course-to-fix leg is silently converted to direct-to navigation. Reference-only queries retain an implementation boundary. When a departure profile is configured, the connected graph identifies heading-to-intercept and course-to-fix guidance.

The common approach starts at BUXOM, then TRAYL, BLAZR and RW10L. The first missed-approach leg is the subsequent climb-to-altitude (`CA`), followed by direct BTG and a hold. Guidance marks that entire suffix as requiring missed-approach clearance; the runway's missed-approach-point marker is not confused with the start of that suffix.

Approach `IF` and `TF` guidance identify lateral targets only; approach execution is not implemented. Raw `+ 03000` means at least 3000 feet, not an exact profile sample. The 18000-foot transition altitude is not LAVAA's top altitude: ATC assigns that. The chart's heading/course is magnetic; map geometry uses true bearings, so an executor must handle the distinction.

## Executable departure slice

Use `config/kpdx-published-departures.json` to run two departure-only flights:

```sh
SHADOW_TELEMETRY=operations-map \
SHADOW_MAP_CONFIG=config/kpdx-published-departures.json \
SHADOW_LISTEN=127.0.0.1:8104 \
cargo run --release --bin shadow-tower
```

The controller still issues pushback, taxi-out and takeoff permissions. The flight then
transitions through `taking_off` → `departing` → `departed`, without landing or reserving
a destination stand. The runway and ground footprint release at the end of the takeoff
stage, before the airborne handoff. Departed aircraft disappear from the map; the traffic
query retains their final pose, handoff edge and progress. That pose is marked last-known,
with its handoff timestamp and speed; later queries do not pretend it is a fresh stationary
aircraft observation. Old flight plans default to the
return lifecycle and remain replayable. `durations.circuit` is the historical serialized
field used for the airborne-stage duration in both lifecycles.

`procedure_flight` supports VI → CF → TF sequences. It solves the heading/course intersection,
requires it to be forward of the aircraft and before the terminating fix, and preserves all
subsequent published fix coordinates. Unsupported legs, conditional restrictions and impossible
intercepts fail loading; no fallback circuit or direct-to shortcut is substituted.

`kpdx-departure-intent.json` supplies illustrative settings: +14.6° east magnetic variation,
100 m/s groundspeed, 5000 ft MSL assigned altitude, 6 m/s climb, 8 m/s initial climb,
and a 25-degree bank limit for airborne procedure turns.
The takeoff adapter hands off at the existing 60-second runway-end point instead of continuing
its old 150-second straight extension. Initial climb altitude is adjusted by the explicit
profile; this is not a validated aircraft-performance simulation. The local equirectangular
projection and no-wind assumption remain deliberate limits. Procedure turns now use
tangent circular arcs with radius `speed² / (9.80665 × tan(bank))`; heading is continuous
and tangent to motion. Roll-in/roll-out dynamics, terrain and airborne separation are
not implemented. The illustrative takeoff/landing adapters are not bank-controlled.

The configured handoff is the first crossing of a **3 NM radius from runway-release position**.
For runway 10L this occurs on the CF leg toward RIVRR, before reaching the fix. The aircraft has
left local control, not completed LAVAA SEVEN. The remaining assigned route stays recorded.
The map's **Departure routes** button shows the actually flown local segment and its handoff
marker. Extending the radius exercises subsequent TF legs, but the loader rejects a boundary
beyond the available procedure branch.

The included preview uses scripted resource-aware clearances; it does not make model calls.
The same exported scenario works with the bounded graph-controller benchmark. Source procedure
data, resolved timing and the selected profile are retained in its journal.

The computed intercept and eligible fly-by fixes anticipate turns. Published fix coordinates
remain unchanged in the graph; the flown curve can pass beside a fly-by fix. The current
adapter accepts only an unmarked waypoint-passage flag for those curves and rejects
fly-over or other marked passage semantics. Turns that overlap or cannot fit are rejected
instead of reducing the radius beyond the configured bank limit. FAA's distinction between
[fly-by and fly-over waypoints](https://www.faa.gov/air_traffic/publications/atpubs/aip_html/part2_enr_section_4.1.html)
explains why these must remain different behaviors.

During an arc, traffic reports the incoming `active_published_edge`, `transitioning_to`,
and signed `bank_deg` (right positive), rather than pretending the plane passed directly
over the corner. `edge_fraction` is the clamped projection onto the incoming nominal leg,
not arc-length progress. The handoff solver checks line/circle and circle/circle intersections,
including handoffs inside a turn. The map overlay samples the flown curve and the selected
aircraft's details show bank angle.

Omitting `max_bank_deg` preserves the earlier straight-segment sampler and serialization
for old recordings. A recorded journal still requires matching scenario/profile configuration
for mapped replay; the profile is embedded in the journal.

Next: a separate inbound lifecycle following the published approach.
