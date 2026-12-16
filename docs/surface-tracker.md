# Section occupancy foundation

`src/surface.rs` is a standalone deterministic resource tracker. It also underpins
the opt-in mapped integration described below; legacy
configurations retain `operations.rs`'s single `surface` reservation.
It has no model calls, timers, or UI. The airport adapter supplies ordered route
sections; the controller requests reservations; movement must pass the tracker.

The [opposing-taxi experiment](opposing-taxi.md) adds circular-wait reports and a
configured forward-route escape using this tracker. It is separate from the mapped
rolling adapter. `reroute` preserves the traversed/occupied prefix and cancels only
future claims; its host must enforce stopped motion and route connectivity.

## Contract

- Sections have stable IDs and an available clearance width in metres. All routes
  through the same physical section must use the same ID, including opposite
  directions. An intersection must be an explicit shared section, not merely two
  edges whose drawings happen to cross.
- A route is a contiguous sequence of section lengths, measured along its path.
  Section traversal lengths can differ between routes through an intersection.
  The simple `add_aircraft` route API rejects repeated IDs. Geographic adapters
  use `add_spans` for overlapping/repeated intervals, including endpoint extensions.
  The tracker does not itself discover geometric conflicts or validate graph connectivity.
- Position is the fuselage midpoint's distance along the route. The tracked
  interval extends half the fuselage length plus configured margin in each
  direction. Progress increases even during pushback; heading is independent.
- `Dimensions::from_openap` reads `fuselage.length` and `wing.span` from the
  existing `openap-rs` aircraft record. Missing, nonfinite, or nonpositive values
  fail instead of silently selecting a default aircraft size.
- Wingspan plus twice the margin must fit every section's clearance width.
  This width describes an obstacle-free corridor, not taxiway pavement width.
  This simple check does not calculate wing sweeps through turns.
- Registration atomically claims all sections touched by the initial footprint.
  `reserve_to` atomically replaces forward claims through a requested midpoint
  distance, including the leading extent. Calling it at the current position
  cancels future claims while retaining occupied sections.
- `advance` requires reservations for the entire swept distance, even for a step
  that jumps over several sections. It releases sections only after the trailing
  extent strictly passes their boundary. Touching a boundary still counts.
- Snapshots expose occupancy separately from reservations. Failed operations
  leave state unchanged. `finish` only removes a plane once its entire footprint
  has left the route; space outside route ends must be managed by the caller.

## Run the exercise

Supply an existing OpenAP data directory containing `aircraft/a320.yml`:

```sh
cargo run --example surface_tracker -- \
  config/surface-intersection.json /path/to/openap/data
cargo test --test surface_tracker
```

The configured exercise uses two A320s on separate approaches to a shared
intersection. Both move along their approaches. A reserves the intersection;
B's request is blocked before A enters and while A's tail remains inside. Once
A clears it, B proceeds. Both eventually leave the tracked routes. Each action
prints a JSON snapshot; expected blocked requests are checked for contention and
no mutation. The geometry, widths, and two-metre margins are synthetic test
choices, not airport operating rules. Unit tests use synthetic aircraft records
and require no external OpenAP installation.

## Integration direction

The initial mapped adapter uses conservative spatial cells (see below). A future
airport adapter can use named sections and explicit junction conflict areas,
preserving source provenance and stable IDs.
The existing topology has node IDs but does not yet define these occupancy areas.
Scripted mapped movement and replay use the section model. The
[operational graph](operational-graph.md) now connects clearance points and shared
resources and supplies read-only conflict explanations. Bounded model trials and
[live segmented operations](live-rolling-operations.md) consume these observations.

This tracker provides mutual exclusion, not deadlock avoidance. Opposing planes
can safely block each other; a controller needs enough lookahead and a clear
exit before admitting traffic into a narrow corridor. Braking distance, stopping
points, rerouting, two-dimensional swept aircraft geometry, neighboring-section
wing conflicts, and durable live scheduling integration remain future work.

## Mapped PDX integration (scripted preview)

The optional `config/kpdx-segmented-flight.json` now connects section tracking to
actual C12/C14 mapped movement, replacing the global surface lock in that mode:

```sh
SHADOW_TELEMETRY=operations-map \
SHADOW_MAP_CONFIG=config/kpdx-segmented-flight.json \
SHADOW_LISTEN=127.0.0.1:8101 cargo run --release
```

Both flights release at tick zero. The map uses the same pushback, taxi, circuit,
landing, and arrival routes as the existing preview. Aircraft remain behind their
clearance points until the necessary sections can be reserved. Their ground
positions advance along the configured one-second samples, releasing trailing
sections during movement rather than waiting for the whole taxi phase to end.

`mapped_surface.rs` partitions the ground paths into stable five-metre spatial
cells in a configured local projection. IDs use grid coordinates (`taxi/x/y`), so
opposing, crossing, and differently sampled paths share resources wherever their
coverage overlaps. Lateral strips include wingspan, the configured margin, and a
one-metre interpolation allowance; the tracker applies aircraft length along the
route. Centerlines extend at endpoints to retain the full initial/parked extent.
These cells are conservative conflict resources, not published taxiway segments.
The admitted width in their section definitions comes from the configured
aircraft envelope; it is not a surveyed obstacle-free corridor measurement.

The aircraft dimensions are explicit A320 values from the OpenAP handbook, with
source recorded in configuration. No network download is needed. A two-metre
margin and the projection/grid choice are simulation assumptions. Airport source
and inferred connector provenance remain in the existing ground-route files.

Reservations cover each pushback or taxi-out phase. Taxi-in reserves exit plus
all remaining taxi movement because those phases have no intervening clearance.
Aircraft waiting at stands or holding short retain their footprint. Departure
footprints are conservatively retained through the whole takeoff phase before
handoff to the runway model; arrival entry footprints are claimed at landing
clearance, before touchdown. Thus the map calls the overlay **held ground
footprints**, not a precise real-time body collision display during runway
transitions. Parked aircraft retain their final footprint as well as their stand.
The map shades these cells when zoomed in, with the explanation below the map.

Version-2 operations scenarios carry the derived section intervals and progress
samples. Journals retain section claim changes and replay them through the same
engine. Invalid clearance proposals leave all claims and phases unchanged. Map
frames omit the large forward-reservation table, but the journal and exported
scenario preserve the evidence. Version-1 scenarios and recorded benchmarks keep
the original whole-surface behavior.

This integration is enabled explicitly by selecting the segmented configuration.
The old map and live-agent configurations stay compatible. The bounded CLI agent benchmark now supports graph observations and an explicit
decision cadence; see `operational-graph.md`. The live entry point now supports
segmented scenarios with durable incremental publication; see
`live-rolling-operations.md`.
No public deployment or paid model calls are needed for this preview.

Remaining limitations include conservative grid blocking, route-following rather
than rigid-body footprints through turns, no braking or deadlock recovery,
coarse runway handoffs, and no surveyed obstacle-envelope validation. Section
tracking enables concurrency but does not guarantee a faster overall schedule.

### Initial comparison

With both flights released at zero, the scripted section run completes at tick
1931 versus 1975 for the coarse surface model (44 simulated seconds earlier).
Resolved clearance waiting totals 478 versus 534 seconds. Both aircraft push
back at tick zero; their arrival ground movements also overlap from tick 1420.
Both park, and the serialized section journal replays exactly through the CLI.
This is one scripted case, not a model-performance claim or a general throughput
result. Inputs and results are recorded in
`docs/benchmark-results/2026-12-04-surface.json`.
