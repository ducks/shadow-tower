# Published PDX procedure context

The first route-knowledge slice imports FAA cycle **2612**, effective November 26–December 24, 2026. It supplies real procedure relationships to the controller before a future airborne executor replaces the illustrative circuit. It does **not** make the existing two-plane replay fly these procedures.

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

Runway 10L's LAVAA branch begins `VI` (heading to intercept), then `CF` (course to RIVRR), then `TF` legs through COSUG, OKKOR and LAVAA. Neither the initial intercept nor a course-to-fix leg is silently converted to direct-to navigation. The guidance query identifies these as requiring implementation.

The common approach starts at BUXOM, then TRAYL, BLAZR and RW10L. The first missed-approach leg is the subsequent climb-to-altitude (`CA`), followed by direct BTG and a hold. Guidance marks that entire suffix as requiring missed-approach clearance; the runway's missed-approach-point marker is not confused with the start of that suffix.

`IF` and `TF` guidance currently identify lateral targets only. They do not execute movement, smooth turns, select an altitude, satisfy restrictions or authorize landing. Raw `+ 03000` means at least 3000 feet, not an exact profile sample. The 18000-foot transition altitude is not LAVAA's top altitude: ATC assigns that. The chart's heading/course is magnetic; map geometry uses true bearings, so an executor must handle the distinction.

Next movement slice: implement initial heading/intercept guidance, explicit ATC altitude/profile selection, and separate departure/arrival lifecycles. A departure should hand off at its route boundary rather than loop into an unrelated approach. The previously discussed three-nautical-mile despawn rule must be reconciled with that boundary rather than truncating an assigned procedure silently.
