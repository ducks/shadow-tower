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

No MCP server or model fine-tuning is involved. Particle's segmented-surface
observation/policy trial is still gated separately; this supplies the shared
query layer that such a trial can use.
