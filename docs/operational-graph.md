# Operational airport graph

Shadow Tower derives an operational graph from the same flight plans and surface
intervals used to enforce movement. It connects stands, pushback limits, holding
points, runway exits, runway ownership, and assigned movements. This is the graph
of the configured routes, not a complete airport procedures database or a new
route planner over every imported OSM feature.

## Relationships and current decisions

Each movement has an ordered path through clearance/exit points, required
resources, and the next movement in that flight's lifecycle. Shared sections,
runway access, destination stands, and common clearance endpoints become explicit
relationships between flights. Ground intervals include the configured aircraft
extent using the same `covered_sections` function as the tracker.

Mapped route adapters supply start, intermediate, and end coordinates. Coincident
points of the same kind share an ID using coordinates rounded to seven decimal
places. Thus the C12 and C14 taxi-out movements terminate at one holding point.
Older journals without those coordinates remain queryable, but their unknown
endpoints remain flight-specific rather than inventing physical connectivity.
Intermediate unnamed merges/crossings are represented by shared ground resources;
they are not yet independently named taxiway-junction nodes. `topology.rs` remains
the source-independent imported network/routing layer; this operational projection
uses the assigned mapped routes and does not infer alternate routes through it.

`State::assess_clearance(tick, flight, permission)` returns:

- The engine's actual allowed/rejected result, including phase, release time,
  pending movement, runway, stand, and surface restrictions.
- Blocking aircraft, exact occupied/reserved section counts, up to six sample
  section IDs per category, and any other required resources they hold.
- The proposed movement and its permanent resource/endpoint relationships.
- The next movement and its relationships, to expose downstream contention.
- A plain-text explanation suitable for the map or a future agent observation.

Relationships are potential contention, not current prohibitions. Both pushbacks
can be permitted while the subsequent taxi routes share ground and converge on
the same holding point. Recognizing that fact does not introduce a new rule
forbidding simultaneous adjacent pushbacks. Procedures, braking limits, minimum
spacing, deadlock policy, and sequencing preferences still need explicit design
and validation.

The assessment uses the engine's pure proposal path and never commits it. A
positive answer is not a reservation: `Clear` revalidates the decision when it is
submitted. The resource-aware scripted policy and map blockage explanations both
use this same query. The static graph is shared immutably across state snapshots
and omitted from each repeated state payload.

## Inspect locally

Start the segmented scripted map as documented in `surface-tracker.md`. Read-only
endpoints are:

```text
/operations/graph
/operations/graph?full=true
/operations/clearance?flight_id=FLIGHT_A&permission=pushback&tick=0&before_clearances=true
/operations/clearance?flight_id=FLIGHT_A&permission=taxi_out&tick=67
/operations/clearance?flight_id=FLIGHT_A&permission=taxi_out&tick=438&before_clearances=true
```

The default graph response contains meaningful endpoints, compact movements, and
relationships. The full response also includes every ground resource and exact
movement requirements. Clearance queries include all recorded actions at the
requested tick by default. `before_clearances=true` instead inspects the decision
point before the first clearance attempt at that tick; responses identify which
query point was used. This matters when a clearance has already been accepted
and would now be rejected as a duplicate. A tick past the recording is rejected, and invalid permissions
are rejected by request parsing. An unknown flight or incorrect phase produces an
explicit rejected assessment. Historical queries run off the async request thread.
They do not generate provider calls or alter the journal.

The same interface is usable without HTTP:

```sh
cargo run --release --example airport_graph -- /path/to/journal.json
cargo run --release --example airport_graph -- /path/to/journal.json 67 FLIGHT_A taxi_out
```

The CLI first verifies the whole journal, then queries a verified prefix. The
library's `Journal::replay_at` checks only the requested prefix; callers accepting
external journals should validate the whole journal once with `replay()` first.
Queries reconstruct state from evidence rather than trusting rendered map frames.

For the simultaneous C12/C14 schedule, A's taxi-out is blocked by B at tick 67.
At tick 438, before that tick's clearances, it is permitted after B's takeoff, while the common holding-point
relationship remains true. The existing scripted completion remains tick 1931.

No MCP server or model fine-tuning is involved. Bounded CLI model trials now
consume the graph and assessment interface described below. Live segmented
execution now uses the same instruction and assessments; see
[live rolling operations](live-rolling-operations.md).

## Bounded graph controller trials

`airport_agent` selects a separate graph prompt for version-2 section scenarios.
Older coarse scenarios retain their original prompt and decision behavior.
Graph observations include compact airport relationships, flight phases and
stage durations, route progress and claim counts, runway/stand owners, configured
aircraft dimensions, pending requests, and their current clearance assessments.
They omit the thousands of raw cell claims. Coordinates are clearance endpoints,
not current aircraft positions. Each serialized observation is capped at 64 KiB.
The artifact records the exact prompt and every observation/reply used.

The movement engine still updates each simulated second. Model calls happen only
when at least one pending request is allowed and the pending requests, their
availability, or a flight phase changes. After a decision, the resulting state
becomes the comparison point, so a deliberately omitted request is not immediately
asked again on the next second of unchanged movement. If traffic is moving,
voluntary waits last until the next such decision opportunity; arbitrary timed
waits are not exposed in this first interface. With no movement or future release,
voluntary waits can repeat one tick later until the call cap. If every pending
request is blocked and no movement/release can change that, the run stops as
`resource_deadlock` without more model calls.

The same typed clearance indices are used as before. Requests in a returned batch
are revalidated sequentially: checks computed before the batch do not grant
reservations. Invalid responses, provider failure, observation limits, horizon,
and call limits retain an incomplete result with no scripted fallback. Version-3
benchmark artifacts identify the new decision policy and include both scripted
baselines with all three journals replay-verified.

Export the mapped scenario without starting a server, then run a capped trial:

```sh
SHADOW_MAP_CONFIG=config/kpdx-segmented-flight.json \
SHADOW_MAP_EXPORT=/new/path/scenario.json cargo run --release
# Supply SHADOW_LLM_ENDPOINT, SHADOW_LLM_MODEL, and SHADOW_LLM_KEY externally.
cargo run --release --example airport_agent -- \
  --scenario /new/path/scenario.json --until 10000 --max-calls 24 \
  --output /new/path/result.json
```

A completed result can be viewed with `SHADOW_TELEMETRY=operations-map`, the same
mapped config, and `SHADOW_MAP_JOURNAL=/new/path/result.json`. This is replay of
actual model decisions, not an ongoing model session. `operations-live` continues
to reject segmented configs before provider access. There is no automatic retry,
repeat run, or public deployment.

## Connected ground and published-airspace graph (version 2)

The optional procedure-context scenario extends the same graph with navigation fixes,
physical runway thresholds, procedure entry points and unresolved instruction termination
nodes. Selected branches are shared across flights; per-flight route intent references
the shared paths. Full catalog branches that are not selected remain in the catalog.

`edges` contains typed clearance movements, published procedure legs, and threshold-to-runway
relationships. Ground clearance paths still reference the detailed occupancy sections through
`requires`; an edge is not itself a new exclusive resource. Published legs carry sequence,
path terminator, course, restrictions, turn direction and vertical angle. `published_paths`
records ordered edge IDs and source cycle/digest. Existing ground relationships and clearance
checks retain their meaning; sharing an airborne edge does not yet enforce airborne separation.

A `VI` termination has no invented coordinates. A `CF` leg retains its intercept requirement.
The approach reaches a distinct physical threshold node linked to the runway resource.
Missed-approach instructions remain a separate gated suffix. These are topological connections,
not permission to follow every edge or a claim that every edge is a straight line.

`/operations/graph` returns the connected summary; `?full=true` adds all ground section nodes.
`/operations/traffic?tick=438` returns both aircraft's actual mapped poses, phase, active
clearance movement, ground edge or stopped node, elapsed stage time and published route intent.
The query is after all recorded actions at that tick and rejects ticks outside the recording.
The same traffic records are included in `/state` snapshots. Pose comes from the same sampler
as the map, including the corrected pushback nose heading.

The fictional circuit has no active published edge. Takeoff and landing have active clearance
movements but no ground-edge claim for their entire sampled trajectory. This preserves the
distinction between the runway resource, its clearance-scale path, and airborne position.
The departure-only scenario now populates `active_published_edge` and `edge_fraction` while airborne. At its configured handoff boundary it retains final route progress in `handoff` and removes the aircraft from the map. Approaches remain reference-only. See `published-procedures.md`.

Bank-limited departure arcs also expose `transitioning_to` and signed `bank_deg`. A transition references both existing procedure edges; it does not invent another published fix or mark a fly-by fix as physically overflown.

### Six-stand controller inputs

The controller observation schema is now `airport_graph_v2`. Clearance checks
retain their current allowed/rejected result, blockers and explanation, but
reference `movement_id` and `downstream_movement_id` instead of duplicating
movement summaries and relationship lists. Resolve these IDs through
`airport_graph.movements` and `airport_graph.relationships`. The complete
graph and read-only clearance endpoints retain their existing representation.
The 64 KiB controller observation cap remains enforced.

The controller instruction explains automatic occupancy-aware spawning:
scheduled flights own no physical space and cannot receive clearances until
the engine spawns them. This state is distinct from an aircraft already parked
at its stand but waiting for its release time.

### Clearance batches and elapsed time

Every request in one controller response executes at the same simulation tick.
Accepting a clearance starts the movement; its occupied space remains held
until the movement reaches the corresponding release point. In particular,
issuing takeoff does not immediately free the aircraft's ground footprint or
runway. A following request in the same batch cannot assume that movement has
already happened. The controller instruction states this explicitly following
the six-stand trial's blocked batch at tick 790. The engine's enforcement and
decision cadence are unchanged.

### Independent arrivals and holding

The mixed scenario adds a synthetic inbound edge and a Hold loop at the approach
entry. Hold is an explicit controller option; omitting a clearance also leaves
the aircraft circling. Land requires a free runway, destination stand and complete
taxi-in route, all acquired atomically. A mid-loop landing clearance waits for
the next approach-entry crossing while retaining those reservations. The graph
does not imply airborne separation or execution of the published approach.

Controller observations now use `airport_graph_v3`: example cell IDs are omitted
from graph relationships and clearance blockers, with all links, owners and
counts retained. Diagnostic APIs retain the full examples. Responses may choose
at most one permission per flight, since Hold and Land are alternatives.
