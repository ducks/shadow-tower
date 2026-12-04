# Section occupancy foundation

`src/surface.rs` is a standalone deterministic resource tracker. It does not yet
replace `operations.rs`'s single `surface` reservation or change live/map behavior.
It has no model calls, timers, or UI. The airport adapter supplies ordered route
sections; the controller requests reservations; movement must pass the tracker.

## Contract

- Sections have stable IDs and an available clearance width in metres. All routes
  through the same physical section must use the same ID, including opposite
  directions. An intersection must be an explicit shared section, not merely two
  edges whose drawings happen to cross.
- A route is a contiguous sequence of section lengths, measured along its path.
  Section traversal lengths can differ between routes through an intersection.
  Repeated section IDs are rejected in this first version. The tracker does not
  validate connectivity against `GroundGraph` or discover geometric conflicts.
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

## Next integration

Build an airport adapter that splits mapped routes into shared sections and
explicit junction conflict areas, preserving source provenance and stable IDs.
The existing topology has node IDs but does not yet define these occupancy areas.
Then use the same section model in scripted movement, observations, and replay
before exposing section-clearance choices to Particle.

This tracker provides mutual exclusion, not deadlock avoidance. Opposing planes
can safely block each other; a controller needs enough lookahead and a clear
exit before admitting traffic into a narrow corridor. Braking distance, stopping
points, rerouting, two-dimensional swept aircraft geometry, neighboring-section
wing conflicts, persistence, and live scheduling integration remain future work.
