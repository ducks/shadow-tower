# Shadow Tower — Architecture

## Status

**Draft — architectural baseline.** This is the intended architecture, not a claim that every component is implemented. The [current implementation](current-implementation.md) and source code describe what works today. Reconcile architectural changes with existing functionality and avoid unnecessary rewrites.

The first domain-neutral core now lives in `crates/sim-core`; see the [integration guide](simulation-core.md) for implemented hooks and limits. Aviation is its first application domain. Other simulations can depend on that crate without the airport application.

## Implemented boundaries (2026-12-16)

- `crates/sim-core`: synchronous, domain-neutral proposals, records, replay,
  resources and scheduling; no network, persistence or web dependencies.
- Airport library: `operations`, `operations_surface`, `surface` and
  `taxi_following` implement transitions and resource/movement constraints.
  `operations_graph` supplies relationships and clearance explanations;
  controller and benchmark modules adapt decisions and collect evidence.
  `surface_traffic` is a separate discrete section model for circular waits and
  configured escape routes; it shares the tracker and core, not the rolling host.
- Application: `main` selects legacy, headless-inspector, mapped-playback or
  live-operations routers. `mapped_operations` adapts configured routes to
  simulation inputs; `mapped_view` projects verified journals onto the map.
  `live_operations` owns a bounded run and syncs its progress before publishing.
- Legacy `server`, `world`, SQLite history and radio workers continue to serve
  observed traffic and single-flight scenarios. Their recordings and lifecycle
  should not be confused with operations action journals.

Live operations freezes simulation time while awaiting decisions. A dedicated
worker handles simulation and persistence; viewers observe one shared run.
Interrupted-run recovery exports durable evidence for replay, not automatic
controller resumption. See [foundation audit](foundation-audit.md) for remaining
integration gaps. The sections below describe the target architecture.

## System overview

Seven logical subsystems form a modular monolith, not necessarily separate processes or crates:

1. Simulation core
2. Airport and aircraft models
3. Scenario and historical data
4. Agent runtime
5. Communications
6. Evaluation and replay
7. Presentation and external interfaces

```text
Historical / synthetic data -> Scenario builder -> Simulation engine
                                                     |          ^
                                              Observations   Validated actions
                                                     v          |
                                                 Agent runtime
                                                     |
                                               Agent decisions

Simulation engine -> Events / snapshots -> Evaluation, replay, web, reports
```

The engine owns authoritative state. Agents receive observations and propose actions; they do not mutate the environment directly.

## Simulation core

The core owns world state, simulation time, scheduled events, action validation, state transitions, modeled invariants, and structured event emission. Simulation time, wall time, event timestamps, and agent response latency are distinct. Support pause, resume, stepping, and acceleration; agent responses must not implicitly advance simulation time.

For fixed initial state, scenario, configuration, random seed, and ordered accepted actions, produce equivalent states and events. Use explicit seeds, deterministic ordering, stable entity IDs, controlled numerical behavior, explicit tie-breaking, and no uncontrolled external I/O during transitions. Replay recorded actions instead of expecting identical LLM responses.

Actions proceed through proposal, authorization, validation against modeled constraints, acceptance or rejection, state transition, and event emission. Rejections are observable and cannot partially mutate state. Authorization, model validity, and physical feasibility are distinct; modeled rules are not evidence of real-world aviation safety.

## Domain model

An **airport** has geographic reference and elevation, runways, taxiways and intersections, aprons, stands and gates, operational areas, resource constraints, and optional airspace and procedure models. Topology should be structured and versioned.

Airport-data adapters translate provider-specific formats into that shared model; the simulation core and presentation do not call a particular data provider to understand the layout. Keep ingestion, topology validation, route selection, and movement as separate responsibilities. Airport models carry source and transformation provenance, including inferred or missing connections. A validated, versioned model should load offline and support both real-world and synthetic layouts. The current PDX prototype imports a bounded OpenStreetMap extract and has a separate FAA pavement adapter; coverage and operational suitability still require review.

An **aircraft** has a stable simulation ID, type and performance profile, operation ID, position and movement state, operational phase, assigned resources, intentions or instructions, and relevant constraints. Start with simplified kinematics and allow replacement without changing agent interfaces.

Arrival and departure lifecycles have explicit, validated, recorded transitions: scheduled, approaching or parked, landing or preparing, taxiing, parked or departing, and completed. Model their differences rather than forcing identical sequences.

Shared resources such as runways, taxiway segments, and stands need occupancy, reservations, availability, constraints, conflict detection, and ownership or assignment. Resolve conflicts in engine rules, not prompts.

## Scenarios and historical data

Scenario builders transform historical or synthetic schedules, aircraft movement, published airport data, aircraft types, weather, and operational assumptions into executable scenarios. Record source identity, retrieval or extraction date, terms, time range, original time zone, transformation version, and known limitations. Preserve distinctions between observation, inference, and synthetic assumption. Normalize timestamps internally while retaining source-time information.

A portable, versioned scenario specifies airport model and version, start and end times, initial state, demand, environment, scheduled events, seed, fidelity, and constraints. Missing details require explicit policies: exclude unsupported operations, apply documented inference, generate synthetic values, or mark them unknown. Do not present inference as historical fact.

## Agent runtime

The runtime registers agents, assigns roles and permissions, builds observations, dispatches decisions, enforces deadlines, parses structured actions, records interactions, and handles failures. The conceptual interface is `observe(context) -> Observation` and `decide(observation) -> ProposedAction[]`.

Support deterministic, LLM-backed, human, and hybrid agents; separate identity from provider. Tower, ground, pilot, gate allocation, airport operations, scheduling, and disruption management are configurable roles, not mandatory processes. Capabilities such as inspecting resources, requesting allocation, proposing taxi movement, communicating, or modifying schedules must be enforced outside the model.

Define observable, configurable behavior for timeouts, invalid output, unavailable providers, conflicting proposals, stale observations, repeated rejections, and excess consumption. Agent failure must not corrupt state. Compare centralized, hierarchical, peer-to-peer, rule-based, and hybrid strategies as experimental variables.

## Communications

Communications are separate from operational authority. Canonical structured messages identify sender, recipient or audience, message type, semantic payload, simulation timestamp, correlation ID, and delivery status. Voice is optional: structured message -> text realization -> speech synthesis -> simulated radio. Speech recognition may propose structured messages, with uncertainty and interpretation errors observable. Generated audio is not authoritative, and synthetic radio must never be transmitted on aviation frequencies.

## Event log and replay

Significant events need an ID, schema version, simulation timestamp, deterministic sequence, type, entity IDs, causation and correlation IDs, and structured payload. Wall-clock timestamps may be retained separately.

Distinguish **action replay**, which reconstructs simulation from the initial scenario and recorded accepted actions, from **playback**, which inspects recorded states, events, and communications. Neither requires live models. Snapshots may accelerate inspection but are an optimization, not a replacement for the scenario and action/event history. Manage snapshot compatibility and event schema evolution.

## Evaluation

Compare AI execution against at least one deterministic policy using the same scenario and constraints. Potential metrics include completed operations, delays, runway utilization, taxi duration, resource conflicts, rejected actions, modeled constraint violations, timeouts, communication errors, model usage and cost, and wall-clock execution time. Distinguish simulation outcomes from implementation artifacts.

Record scenario and engine versions, agent implementation, model identifiers and configuration, seed, evaluation configuration, and relevant dependency versions. Reports should be reproducible from stored artifacts.

## Presentation, persistence, and deployment

Rust, HTMX, SSE, and dedicated visualization components are the preferred direction without making the engine depend on the web interface. The UI is an observer and authorized command client, not the source of truth. It should eventually expose airport maps, aircraft and resource state, controls, agent activity, communications, event timelines, scenario selection, replay, and reports.

Favor local-first single-machine execution, minimal infrastructure, portable scenario files and experiment artifacts, configurable providers, and offline deterministic agents. Select persistence based on access patterns. Distributed deployment is not initially required.

## Testing

Use unit tests for transitions, permissions, resources, event order, and invariants; property-based tests for generated scenarios; integration tests for persistence, replay, and adapters; scenario tests for complete synthetic runs; differential tests for policies on identical scenarios; and fault injection for malformed actions, unavailable providers, stale observations, and disruptions.

## Open decisions and engineering constraints

Preserve the implemented crate, storage, movement and artifact boundaries above. Defer additional splits, distributed storage, a generalized agent framework and historical-provider choices until evidence justifies them. Record consequential decisions in ADRs.

Avoid premature microservices, model-specific domain logic, excessive physical fidelity, hidden mutable state, implicit real-time assumptions, unversioned artifacts, and authoritative LLM output. Prefer small replaceable interfaces and reproducibility.

## Architectural success criteria

A scenario can run without an AI provider or web interface; the same scenario supports different agents; recorded actions can reproduce a run; invalid actions cannot bypass constraints; historical and synthetic data remain distinguishable; experiments produce comparable evidence; and new airport models do not require rewriting the core. Enforce these criteria with automated tests where practical.
