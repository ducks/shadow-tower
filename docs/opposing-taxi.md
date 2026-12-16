# Opposing taxi: circular waits and configured escape routes

The headless `opposing_taxi` example compares an unresolved opposing-traffic
scenario with a deterministic controller that selects a configured passing-bay
route. It uses `surface::Tracker` for reservations and footprint occupancy, and
`shadow_sim_core` for pure transitions and exact action/event replay.

This is a section-based scheduling experiment. It is not yet connected to the
rolling PDX map, live controller, radio or action catalog. Those modes still lack
opposing-traffic resolution. No model calls or OpenAP data are required.

## Run and inspect

From the repository root, choose a new output filename:

```sh
cargo run --release --locked --example opposing_taxi -- \
  config/opposing-taxi.json /tmp/opposing-taxi-run.json
cargo run --release --locked --example opposing_taxi -- \
  --replay /tmp/opposing-taxi-run.json
```

The output contains the complete scenario and two runs. Each has its policy,
stop reason, ordered action/event records, and a frame for the initial state and
every accepted action. Frames expose route IDs, progress, occupied/reserved
sections, finished aircraft, blocking owners and circular-wait groups. Replay
recomputes every transition, compares events and frames, and checks the stop reason.
The writer refuses to overwrite an existing file.

For the bundled fixture:

| Policy | Outcome | Tick |
| --- | --- | --- |
| Continue assigned routes | Circular wait; both aircraft remain incomplete | 7 |
| Select a configured escape | Both aircraft finish; all claims released | 44 |

At tick 7, EASTBOUND owns `west_lane` and needs WESTBOUND's `east_lane`.
WESTBOUND owns `east_lane` and needs EASTBOUND's `west_lane`. Neither can advance
under its assigned route. The report identifies both blocking edges; it does not
infer deadlock merely because a plane has waited for a long time.

The escape policy selects EASTBOUND's `via_bay` route at that same tick. The
instruction changes no position or occupied footprint. Subsequent advances move
it into `passing_bay`; its original section releases only after the tail plus
margin clears. WESTBOUND can then proceed, freeing the remaining route. This is
a configured alternative, not a searched route or a guarantee that every cycle
has a resolution. A blocked or absent escape leaves the run explicitly incomplete.

## Configuration and controller contract

`config/opposing-taxi.json` supplies the horizon, step distance, section identities
and widths, directed connections, aircraft dimensions/margins, initial routes and
named alternatives. Route names and airport names are not hardcoded in the model.
Every adjacent route pair must appear in `connections`; routes cannot repeat a
section, must fit the aircraft's width and must retain the initial destination.
Connections are synthetic topology assumptions, not reviewed geographic geometry.

`surface_traffic::TrafficModel` accepts:

- `advance`: exactly the next logical tick, attempting one configured distance
  step per active aircraft in stable ID order.
- `reroute { flight_id, route_id }`: at the current tick, for an aircraft in a
  circular wait, choosing an existing configured route. It must preserve all
  traversed intervals through the current leading extent and allow a next step.
  Movement occurs only on a subsequent advance.

Failed actions leave the original state unchanged. `Tracker::reroute` retains
position, dimensions, margin and occupied sections while cancelling unoccupied
future reservations. Its host must enforce stopping and connectivity. The
section experiment considers rejected moves stopped; a kinematic integration
must additionally prove zero speed and account for braking before changing routes.

Reports probe the next reservation without mutation. Each blocked aircraft has
one deterministic blocking owner/section; cycles in that dependency graph prove
circular waits under the assigned routes. This compact report need not enumerate
all possible cycles when a move has multiple blockers. A one-way wait on moving
traffic is a queue, not a cycle. No elapsed-time threshold is used.

## Rolling operations detection

The airport scheduling engine now also detects circular waits during rolling
taxi. Run this separate synthetic scenario with a fresh journal path.

```sh
cargo run --release --locked --example airport_schedule -- --scenario config/rolling-opposing.json --output /tmp/rolling-opposing.json
cargo run --release --locked --example airport_schedule -- --replay /tmp/rolling-opposing.json
```

Both commands intentionally exit 1 for an incomplete schedule. At tick 39,
FLIGHT_A needs the east section held by FLIGHT_B, which needs the west section
held by FLIGHT_A. The command prints both dependencies. Replay derives the
report from the existing journal without adding new event types.

The engine checks stopped aircraft against current reservations using the
same braking calculation as movement. A dependency requires zero possible
progress on the next step. Each aircraft reports one limiting section.
Only a cycle among stopped taxiing aircraft ends the run early. An ordinary
queue can still move once its blocker clears. The benchmark stops with
`resource_deadlock` and includes `taxi_deadlock` in its results. Live and
playback snapshots expose the same field and the banner names the blockers.
The passing-bay action remains limited to the discrete experiment above.

## Limits and next integration

Each tick is one discrete movement opportunity, not a calibrated duration. There
is no acceleration, turn geometry, reversing, pushback, same-section following,
runway authority or airborne separation. Sections have exclusive ownership;
sharing a section ID is the only source of geometric conflict. Route ends assume
safe untracked space, and completion requires the entire footprint to leave the
tracked route. This fixture validates resource coordination, not physical taxi
maneuvers at PDX.

Before exposing rerouting in live rolling operations, supply reviewed alternate
geometry and clearance endpoints, integrate stopped/braking state, update map
route projection and the controller capability catalog, and verify replay of
both existing and changed routes. The new command is not advertised to existing
model controllers until those pieces exist.

## Validation

```sh
cargo test --release --locked --test opposing_taxi --test surface_tracker
cargo test --release --locked --example opposing_taxi
```

Tests cover persistent two-aircraft and three-aircraft cycles, ordinary queue
clearance, an occupied passing bay, invalid route geometry/width/connectivity,
atomic rejection, preservation of occupied intervals, trailing release, completion
and serialized action replay. The example also verifies its generated runs.
