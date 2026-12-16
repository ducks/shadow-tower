# Hooking into the simulation core

`crates/sim-core` is the reusable boundary. Add `shadow-sim-core = { path = "../shadow-tower/crates/sim-core" }` to a consuming Rust project's dependencies (adjust the path). You do not need the Shadow Tower binary, airport assets, Tokio, SQLite, or an AI provider. Its only dependency is Serde for portable snapshots and records. The crate's [quickstart](../crates/sim-core/README.md) is compiled as a documentation test.

## The hook

Implement `Model`: choose `State`, `Action`, `Event`, and `Error`, then implement one `transition(&state, tick, &action)` function. Keep configuration and seeded random state in the state, and do external work outside the transition. Clone state before making changes. Avoid shared interior mutability: cloning an `Arc<Mutex<_>>` does not isolate a proposal.

A host sends commands from a script, UI, agent, or network adapter through exactly the same `Simulation::propose` method. An agent may propose an action; the model validates it. On success the host receives `(next_simulation, accepted_record)`. Rejection leaves the existing simulation untouched. Observe state through `state()`; expose a filtered observation if agents should have partial knowledge.

Persist the record before replacing the current simulation. Keep proposal, persistence, and replacement under the same host lock or single-writer event loop. Do not retain proposals across other commits: returned replacements are snapshots, not concurrency-safe commit tokens. A database failure means discard the proposal. Publishing UI events happens after successful persistence and replacement. The core performs no I/O and does not retain an unbounded history.

## Time, resources, and replay

Ticks are unsigned logical units. The host defines their duration and controls pause, acceleration, and pacing. Equal ticks are permitted; accepted records have strictly increasing revisions. `Scheduler` orders by `(tick, insertion order)`, permits scheduling at its current tick, and rejects scheduling before the last popped tick. It is an optional action queue, not a background executor. Rejected actions are consumed by the host, which decides whether to retry.

Include `Resources` in model state when actors share exclusive capacity. Register names up front; acquire/release enforce known resources and owner identity. Acquire is deliberately not idempotent: a second acquisition, even by the same owner, is rejected. Clone state before a multi-resource change, then return it only when every operation succeeds. Model the distinction between a reservation and physical occupancy in your domain; this initial registry represents exclusive ownership only.

Serialize `Record<Action, Event>` with Serde using your preferred format; derive Serde on domain types. Replay starts with identical initial state and applies accepted records through `replay::<YourModel>`. Replay recomputes actions and compares record version, revision, tick, and ordered events. This detects ordering and event mismatches, not every possible model change: records do not include state hashes. The host must store a run ID, model/configuration version, initial state, seed, and any input dataset version alongside records. Keep separate streams per run. Do not replay records against a different model implementation and assume matching events prove matching state. Rejected requests can be logged separately for auditing.

Snapshots are serializable, but the core is not a journal or recovery service. If pending scheduled actions are part of recovery, persist their schedule and insertion order too; accepted records alone cannot reconstruct future requests. Feed external observations into actions, rather than fetching mutable external data during a transition.

## Implemented integrations

- `src/kernel.rs` adapts the existing departure timing and takeoff-clearance transitions to this core. The web application's existing save-before-replace behavior and legacy recording format remain in place; generic records are not yet its durable journal.
- `cargo run --example runway_contention` runs two headless aircraft competing for one runway. One is rejected, the first vacates, then the second departs. It verifies replay equality. Clearance holds exclusive ownership until a modeled vacate action; vacate timing is scripted.
- `operations::AirportModel` adds a reusable multi-flight lifecycle with timed movement, stand/runway/surface ownership, atomic clearances, and journals of accepted and held decisions. Run `cargo run --example airport_schedule`; see [two-flight scheduling](two-flight-schedule.md). The same airport model also drives mapped playback and bounded live multi-flight operations; see [live rolling operations](live-rolling-operations.md). Legacy single-flight modes retain their separate host.
- `cargo run -p shadow-sim-core --example workshop` runs two jobs competing for a lathe through the same core, with no aviation dependencies.
- `surface_traffic::TrafficModel` models discrete section movement, circular-wait
  reports and configured forward rerouting. The [opposing-taxi example](opposing-taxi.md)
  compares unresolved and resolved runs and verifies records and observation frames.

The domain-neutral crate supplies mechanisms, not airport behavior. Multi-aircraft movement, ground reservations and controller validation live in the airport library; HTTP presentation and durable live publication live in the application. Legacy ground permissions, circuit/landing logic and clocks have not all migrated into one host. Airborne separation, wake turbulence, general physical collision detection and certified operational fidelity remain outside the implemented model. Live journal recovery exports evidence without resuming a controller run.

Validate with `cargo test --workspace --all-targets` and `cargo test -p shadow-sim-core --doc`.
