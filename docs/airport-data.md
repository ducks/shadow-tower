# Airport data experiments

Shadow Tower's ground graph is source-independent. The offline OpenStreetMap adapter accepts an Overpass JSON response containing `node` and `way` elements. Include the nodes referenced by ways; a way's geometry alone is not enough. The adapter imports runway, taxiway and taxilane ways and point gates or parking positions. It only connects features that share an OSM node ID. It does not infer links between a gate and a nearby taxilane or between geometrically crossing ways. One-way tags are respected where explicitly present; missing tags do not establish operational authorization.

Inspect a saved extract without running the web application or querying a live service:

```sh
cargo run --example inspect_osm -- /path/to/extract.json KPDX extract-version
```

The source version should identify the extract, such as its timestamp or content hash. The JSON report includes source provenance, node and directed-edge counts, weakly connected component counts, and isolated-node counts. Weak connectivity ignores direction and does not establish that a usable directed route exists. The example does not verify source completeness, airport procedures, or a gate-to-runway route.

The topology and OSM adapter are experimental. They do not yet drive the app's departure scenario, and the project has not validated a real PDX extract. Retain OpenStreetMap attribution and source information with any imported model. The fictional taxi route in the current demo is not sourced airport geometry.

## FAA airport-diagram surfaces

The separate FAA adapter reads saved AM_Taxiway GeoJSON and preserves pavement polygon rings, airport identifiers, designators, surface codes, and operational status. It does not turn pavement into centerlines or a routing graph. The caller must identify the source cycle and ensure a complete, untruncated extract; an explicitly partial test extract is not a complete airport model.

```sh
cargo run --example inspect_faa -- /path/to/taxiways.geojson KMEM extract-version
```

On 2026-11-25, direct queries for KPDX returned zero features from the FAA's `AM_Taxiway`, `AM_Runway`, `AM_Apron`, and `AM_Building` services. Equivalent KMEM queries returned records, and the adapter parsed a two-feature KMEM taxiway sample. This is not a conclusion about every FAA dataset: the FAA publishes a PDX airport diagram, and other sources or service versions may have coverage. The two-feature sample is not a complete Memphis extract.

## Aerial pavement experiment (2026-11-25)

`tools/airports/pavement.py` creates runway pavement proposals as GeoJSON and a
PNG review overlay. This first experiment uses OurAirports runway endpoints and
widths, then compares the rectangles with actual aerial photography. It does not
perform image segmentation or trace taxiways. The demo now displays a bundled copy
of its runway output; aircraft movement is unchanged.

Sources:

- [OurAirports runway records](https://github.com/davidmegginson/ourairports-data/blob/main/runways.csv).
- [Oregon Statewide Imagery Program (OSIP), summer 2024 imagery](https://imagery.oregonexplorer.info/arcgis/rest/services/OSIP_2024/OSIP_2024_WM/ImageServer).
  The source is one-foot imagery. Our overview export is resampled to 2400 × 1240;
  it is not a one-foot-per-pixel inspection image.

Run from the repository root with Python 3.11+ and Pillow 10.1+:

```sh
# Network download into a fresh input directory, then generate outputs.
python tools/airports/pdx/fetch_reference_data.py
python tools/airports/pavement.py
# Rebuild offline from preserved inputs.
python tools/airports/pavement.py
python -m unittest discover -s tests -p 'test_runway_pavement.py'
```

Local artifacts live under gitignored `data/pavement/`: `aerial.jpg` is the raw
overview, `imagery.json` preserves the actual returned Web Mercator extent,
`runways-source.json` preserves the three source records, and `review/` contains
`runways.geojson`, `overlay.png`, and a manifest with input and script hashes.
Archive that whole directory for the blog; generated files are not committed.
Use `--input` and `--output` on the core tool to preserve separate experiment revisions. Fetching
refuses to overwrite existing evidence. The first download was made on 2026-11-25;
subsequent scripted downloads record their UTC retrieval timestamp.

The first overlay visually follows all three runway corridors at overview scale.
All three reported widths are 150 ft (45.72 m). Endpoint-derived lengths differ
from reported lengths by approximately 6.1, 2.9, and 3.5 m, respectively. Preserve
those discrepancies rather than silently stretching the source coordinates.
10L/28R has displaced thresholds; yellow lines show their reported offsets, while
cyan rectangles extend to the source runway endpoints. Shoulders, blast pads,
turning areas, and individual pavement boundaries are not extracted.

Geometry uses local WGS84 meridional/prime-vertical scales. Image projection uses
EPSG:3857 and the service's returned extent, which may differ from the requested
bounding box due to aspect-ratio adjustment. These are approximate proposals,
not survey measurements; GeoJSON features remain marked unreviewed until a more
detailed review. The imagery and runway records also represent different dates.

Next: inspect higher-resolution crops, record measured boundary corrections as
separate revisions, and test tracing a broad apron or taxiway region. Keep the
original image, initial proposal, corrections, and provenance so the blog can
distinguish source-based construction from genuine image-derived geometry.

### Provider-neutral inputs

The reusable offline tool is `tools/airports/pavement.py`. The optional PDX recipe
is `tools/airports/pdx/fetch_reference_data.py`; only that adapter knows about
OurAirports CSV fields, OSIP, ArcGIS responses, or the PDX bounding box. Its
`--normalize-only` option converts previously downloaded raw inputs offline.
Other imagery providers or manually surveyed/traced coordinates can produce the
same two input files without using that adapter.

`runway-input.json` uses WGS84 longitude/latitude pairs and meters:

```json
{
  "version": 1,
  "airport": "TEST",
  "source": {"name": "Manual reference measurements"},
  "runways": [{
    "id": "r1", "name": "09/27",
    "a": [0, 0], "b": [0.01, 0], "width_m": 45.72,
    "reported_length_m": 1113.2,
    "a_threshold_m": 0, "b_threshold_m": 0
  }]
}
```

`reported_length_m`, threshold offsets, surface, and closed status are optional.
`image-input.json` describes any north-up local image, including PNG or JPEG:

```json
{
  "version": 1, "image": "aerial.jpg",
  "crs": "EPSG:4326", "bounds": [-0.002, -0.003, 0.012, 0.003],
  "width": 1400, "height": 600,
  "source": {"name": "Example georeferenced image"}
}
```

Bounds are `[west, south, east, north]` in the declared CRS; EPSG:3857 is also
supported. Rotated imagery or another CRS must be rectified/reprojected first.
Keep attribution, source URLs, acquisition/retrieval dates, and transformations
in the source objects. The core retains those objects in the output evidence.

### Demo integration

`config/kpdx-pavement-input.json` preserves the normalized reference input and
`config/kpdx-pavement.geojson` is the generated display artifact. Both are bundled
with the project so startup requires neither network access nor local research
downloads. To regenerate the bundled geometry without imagery or Pillow:

```sh
python - <<'PY'
import importlib.util, json
from pathlib import Path
spec = importlib.util.spec_from_file_location('pavement', 'tools/airports/pavement.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
source = json.loads(Path('config/kpdx-pavement-input.json').read_text())
Path('config/kpdx-pavement.geojson').write_text(json.dumps(module.build(source), indent=2) + '\n')
PY
```

Zoom into the airport to see polygons and displaced thresholds.
Departure mode starts fitted to the airport. Wide zoom levels and old recordings without
pavement use the original runway centerlines. The app saves display geometry with
the airport in recordings; it does not need OSIP or any other imagery provider at
runtime. Aerial backgrounds and a complete airport routing graph remain future work.
The short K1 tracing experiment below now supplies optional movement geometry. Displaying a polygon does not make it part of aircraft motion or collision
validation.

## K1 connector trace

The first image-derived route is a short section of the **K1 connector to 10L**.
Its name and connection were visually checked against the [FAA PDX diagram,
cycle 2611](https://aeronav.faa.gov/d-tpp/2611/00330AD.PDF), effective October 29
through November 26, 2026. The chart labels K, K1, and the adjacent runway ends;
it also depicts a closed branch near the northwest ramp, which this trace avoids.
The diagram is our naming/connectivity reference; imagery supplies estimated
coordinates. There is public reference data even though the FAA GIS queries did
not produce usable PDX geometry.

The source pixel selections and georeferencing are in
`tools/airports/pdx/k_k1_trace.json`; `tools/airports/trace_ground_route.py` converts
these into `config/kpdx-taxi-trace.json`. The converter is offline and has no
provider-specific fetching logic. Both the source trace and output preserve the
image request URL, acquisition-year attribution, chart URL/effective dates, and
image/PDF hashes. The last lineup point is anchored approximately 65 m along the
source runway centerline, an explicit simulation join rather than a surveyed point.

```sh
python tools/airports/trace_ground_route.py tools/airports/pdx/k_k1_trace.json \
  --output config/kpdx-taxi-trace.json \
  --image data/pavement/taxi/aerial.jpg \
  --overlay data/pavement/taxi/trace-overlay.png
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=traced cargo run
```

Omit `--image` and `--overlay` to regenerate geometry without local imagery or
Pillow. The saved image metadata includes the export URL for reproducing a crop;
an exact-image hash is checked before rendering a trace overlay. For another
source, supply an image and its EPSG:3857 or EPSG:4326 north-up extent plus pixel
paths under the same trace schema.

Local blog evidence lives in `data/pavement/taxi/`: the original image, chart PDF,
initial rejected edge-biased overlay, corrected overlay, and demo screenshot.
The first trace followed the inside pavement edge; visual overlay review caught
that and the route was narrowed to a short centerline section. Cyan shows movement
to the hold point; orange shows lineup after the simulated clearance.

Limitations: the aerial image is from 2024 and the diagram from 2026. Geometry,
centerline choices, and hold position remain approximate and operationally
unverified. The aircraft starts on the connector, not at a gate. The partial K1 pavement proposal validates all 16 planned centerline segments against
the pavement union at build time; its two clipped study edges are not physical pavement
edges. This does not check the aircraft footprint. There are no
turn-radius checks, multi-aircraft conflicts, or separate
taxi and lineup permissions. Runway occupancy is conservatively true throughout
lineup. `SHADOW_TAXI_DEMO=1` still selects the old fictional route; `traced` opts in
to this experiment. The tracing does not imply a complete validated airport graph.

Checks: the Rust transition test verifies indefinite hold, rejection before
readiness, runway reservation after clearance, and continuous lineup-to-takeoff
positions. `tests/mock_traced_taxi.py` exercises invalid/valid pilot readback,
phases, occupancy ordering, and source geometry preserved in the saved recording.


## Buildings and ground context

The offline `config/kpdx-context.geojson` bundle contains a bounded OpenStreetMap
extract fetched on 2026-11-26: 56 buildings, 6 terminals, 5 hangars, 14 aprons,
111 taxiways, 35 taxilanes, 53 gates, 45 jet bridges, 178 parking-position
features and 76 holding-position features. Counts include points and ways;
they are not counts of unique operational facilities. No features were skipped.
The XML map API succeeded after the earlier Overpass access failures.

`tools/airports/import_osm_context.py` converts an existing XML extract offline,
preserving source IDs, tags, way node IDs, timestamps and source SHA-256.
`tools/airports/pdx/fetch_osm_context.py` is an optional bounded PDX fetch recipe:

```sh
python tools/airports/pdx/fetch_osm_context.py
python tools/airports/import_osm_context.py data/airport-context/osm.osm \
  --source data/airport-context/osm-source.json --output config/kpdx-context.geojson
```

The renderer consumes GeoJSON without fetching a map provider at runtime. It shows
mapped building outlines, aprons and ground connections with progressively detailed
labels. Drag, scroll, pinch, keyboard arrows and +/- navigate; Home or Fit airport
resets the camera. A scale bar and north indicator replace the fixed radar rings.
The context is saved with recordings; old recordings can omit it.

These mapped lines have not been validated for aircraft routing. No new connection
is inferred across gaps, and the simulation still uses the reviewed K1 route.
The extract covers only part of the airport. Unsupported relation holes and missing
geometry are reported rather than guessed. Source: [OpenStreetMap contributors](https://www.openstreetmap.org/copyright), ODbL.
A separate exploratory county building download hit its 500-feature transfer limit
and is not included in the bundle.

## Ground connectivity inspection

`tools/airports/inspect_ground_network.py` audits the existing context bundle
without network access or geometry snapping. It distinguishes gate points, parking
points, and parking lines even when they share a reference such as C12. Only shared
source node IDs connect taxiway, taxilane, and parking-position line segments.
Buildings, passenger jet bridges, geometric crossings, and matching names do not
create aircraft routing edges. Explicit one-way tags are respected; absent tags
are assumed bidirectional for structural inspection only. Access=no, disused,
construction and conditional restrictions exclude a feature pending review.

```sh
python tools/airports/inspect_ground_network.py config/kpdx-context.geojson \
  --inspect C12 --inspect K1 \
  --start 12537602197 --goal 8074090807 \
  --output data/airport-context/network-audit.json \
  --review-geojson data/airport-context/network-review.geojson
```

The current extract has 1,657 line-network nodes, 1,676 source segments, and 89
weak components. The largest components have 1,422 and 59 nodes; many parking
lines are isolated. Component membership is diagnostic, not proof a directed route
exists. Components are numbered deterministically for this input only.

C12 has three distinct source features: gate point `osm-node-738663068`, parking
point `osm-node-9728659342`, and parking line `osm-way-1354785970`. The parking
line's outer endpoint `12537602198` stops about 3.87 m from the interior of
taxilane segment `6285234615`–`9728631279` on `osm-way-671176142`. This is a gap in
source connectivity, not evidence of missing real pavement. Nearest-segment gap
candidates use a local projection and are exported for inspection; they never
become graph edges. The C12-to-K1 query correctly returns `disconnected`.

A separate query from taxilane node `6285234615` to K1 node `8074090807` returns
a roughly 736 m structural path with 35 legs via unnamed segments, T, K, and K1:

```sh
python tools/airports/inspect_ground_network.py config/kpdx-context.geojson \
  --start 6285234615 --goal 8074090807 \
  --output data/airport-context/taxilane-to-k1.json \
  --review-geojson data/airport-context/taxilane-to-k1.geojson
```

Each leg retains its source feature, tags, node endpoints, length, and inference
flag. The JSON includes the input SHA-256 and collection provenance. Review GeoJSON
contains selected source features, candidate gap lines, and any structural path.
Candidate gap lines are explicitly labeled and must not be consumed as routes.

This tool does not check runway-polygon crossings, aircraft envelopes, turn radii,
pushback, current occupancy, or complete operational restrictions. Excluding runway
centerlines from routing does not prevent a taxiway from crossing a runway. Results
are not connected to simulation movement or controller tools yet. Tests cover
intersecting/coincident-but-distinct nodes, directed routes, nearest-segment gaps,
restriction exclusions, source traceability, and conflicting coordinates.

### C12 and K1 geometry review (2026-11-26)

`config/kpdx-ground-review.json` records explicit simulation-only review decisions
against the exact SHA-256 of the context bundle. The original OSM bundle is not
modified. `--review` applies the decisions to a copy, splitting the identified
source segments and inserting clearly inferred connections with evidence.

- **C12:** the 3.87 m parking-line/taxilane gap lies on continuous apron pavement
  in the inspected OSIP 2024 image. Accept a short inferred topological connector
  to a new point on the identified taxilane segment. This is not a traced pushback
  maneuver or proof of exact centerline alignment. The gate point and parking point
  remain separate; the route starts at the parking-line node, not the terminal.
- **K1:** the direct OSM branch follows the pavement corridor in the aerial overlay.
  The earlier query destination `8074090807` lies past the reviewed stop point,
  near the holding markings. It must not substitute for that hold point. Split
  source segment `2679614806`–`2679614808` and join it to the already reviewed
  approach with a 2.61 m inferred connection. Follow the stored approach to
  `review:k1-hold`; no lineup geometry is included in this route.

```sh
python tools/airports/inspect_ground_network.py config/kpdx-context.geojson \
  --review config/kpdx-ground-review.json \
  --start 12537602197 --goal review:k1-hold \
  --runway-pavement config/kpdx-pavement.geojson \
  --output data/airport-context/review/c12-to-k1.json \
  --review-geojson data/airport-context/review/c12-to-k1.geojson
```

Result: approximately 953.5 m, 44 legs, via C12, an unnamed taxilane, T, unnamed
segments, K, K1, and the reviewed approach. The complete route was overlaid on the
airport aerial for corridor review. It has no centerline intersections with the
three supplied approximate runway polygons. That check does not include aircraft
footprints, protected-area buffers, current operational status, or clearances.

Evidence is under `data/airport-context/review/`: `c12.jpg`, its georeferencing
metadata, `c12-overlay.svg/png`, `k1-overlay.svg/png`, `route-overlay.svg/png`, and
route reports. The manifest retains source request URLs and evidence hashes.
The image predates the 2025 C12 mapping edits; acceptance is limited to visible
pavement continuity for simulated topology. Pushback, turns, and aircraft envelope
remain unvalidated. The live aircraft still uses the original short K1 scenario;
this review does not switch its route.

Tests verify source-version pinning, preserving the original bundle and one-way
rules, tagging inferred legs, terminating at the traced hold rather than the old
OSM target, and detecting polygon crossings with both endpoints outside.

## C12 movement generation

`tools/airports/pdx/build_c12_departure.py` builds the opt-in movement bundle:

```sh
python tools/airports/pdx/build_c12_departure.py
SHADOW_TELEMETRY=departure SHADOW_TAXI_DEMO=c12 cargo run
```

It applies the source-hash-pinned ground review and the additional
`config/kpdx-c12-movement-review.json` before routing. Movement review was necessary:
source way `1355192495` doubles back from node `6285234614` to `6285234615`, causing
an almost 180-degree turn in a naive path. A 0.55 m inferred connection from
`6285234614` to the overlapping apron-lane segment bypasses that kink. The focused
OSIP 2024 image supports continuous apron at that location. The source bundle is
unchanged, and the added connection is explicit in the recorded structural route.

The builder derives a quadratic pushback curve from the stand line and the forward
taxi direction. It backs onto the lane in the opposite direction, pauses, then
moves forward with approximately continuous nose heading. The corner construction
uses 20 m trim distances, not a claim of a certified minimum turning radius.
Forward taxi suppresses vertices under 3 m spacing and rounds corners with up to
10 m trims, limited to one quarter of adjacent segment lengths. The original
source path is preserved in provenance; these adjustments apply only to the
movement proposal. Terminal gate and aircraft parking point remain distinct from
the parking-line start position used by the simulated aircraft.

The five-second stand wait, 1.5 m/s pushback, ten-second disconnect pause and 4 m/s
taxi are scenario assumptions. Pushback and taxi centerlines are checked against
the bundled approximate runway polygons; no intersections were found. Generated
geometry is not a validated pushback procedure, turning envelope, acceleration
model, or conflict-free multi-aircraft route. Ground clearance is automatic; the
existing takeoff-clearance/readback flow still governs entry via K1 lineup.

Rust tests sample the full sequence each second, checking tail-first pushback,
stationary disconnect/hold, heading/position continuity, rejection of early
clearance, and continuous handoff into lineup. Python tests reproduce the bundle,
check stage joins, reverse-to-forward tangent alignment and stale-review rejection.
`TEST_TAXI_MODE=c12 python tests/mock_traced_taxi.py` exercises server phases,
invalid/valid readbacks, occupancy ordering and recording provenance with a local
mock model. The default invocation continues to check the short K1 scenario.

Local evidence: `data/airport-context/review/c12-movement-overlay.svg`,
`c12-movement-overlay.png` and `c12-departure-demo.png`.

### A4 return to C12

Run `python3 tools/airports/pdx/build_arrival_taxi.py` to regenerate
`config/kpdx-arrival-taxi.json`. The generator uses the bundled source graph,
both existing C12/apron reviews, runway geometry and pavement polygons. Input
hashes, source legs and inferred connections travel with the movement plan;
there is no runtime imagery-provider dependency.

The optional return scenario stops its illustrative landing rollout halfway
along 10L, before the mapped forward A4 exit (the landing-only scenario still
stops at 70%). A synthetic on-runway segment joins A4, then the graph follows
an unnamed connector, K, T and the reviewed apron links back to C12. Corners
are rounded with up to 10 m trims. This remains constant-speed geometry,
without aircraft turning-envelope or braking validation.

The runway stays occupied until the aircraft reference point reaches a rounded
route marker adjacent to source node 1473388925, beyond A4's mapped hold
position. This is a conservative simulation release point, not a verified
tail-clearance measurement. The generator rejects any subsequent intersection
with the bundled runway polygons or an exit crossing a different runway.
