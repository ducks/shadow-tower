# Shadow Tower — Roadmap

## Status

**Draft — milestone-driven development plan.** These are desired capabilities and acceptance criteria, not a claim the repository starts from scratch. Audit existing functionality, map it to milestones, and preserve working components. See [current implementation](current-implementation.md).

## Current position (2026-12-16)

The latest implemented increment is [durable live operations with rolling
taxi](live-rolling-operations.md): six independent departures and two arrivals,
segmented surface reservations, scripted or model control, incremental publication,
and recoverable replay evidence. The domain-neutral kernel and headless journals
are implemented. The December 13 bounded Particle trial completed all eight
flights; it is one integration result, not a reliability estimate.

The progress notes below are dated history, not the current backlog. In particular,
live mapped multi-flight movement and segment occupancy are no longer future work.
A headless [opposing-taxi experiment](opposing-taxi.md) now detects circular waits
and resolves a configured section-based fixture through a passing bay. Integration
with rolling movement and live controllers remains open. Remaining boundaries
include rolling return flights, live opposing-traffic resolution and rerouting,
airborne separation, automatic live-run resumption and
historical-day reconstruction. See the [foundation audit](foundation-audit.md)
for the current module inventory and milestone assessment. No public deployment
change is implied by the local live-operations work.

## North star

**Simulate one complete historical operating day at one airport, with autonomous agents coordinating all modeled operations, and produce a reproducible evaluation against a deterministic baseline.** The system should run, observe, inspect, and replay the experiment.

Build vertical slices; establish deterministic functionality before introducing an AI dependency; add fidelity to answer research questions; define acceptance criteria first; and keep milestones independently demonstrable. A milestone is complete only when its criteria are satisfied.

## M0 — Foundation and repository audit

**Goal:** Establish the existing baseline and gaps.

Inventory functionality, modules, dependencies, simulation concepts, hardcoded assumptions, and coupling. Establish domain boundaries and initial event/action schemas. Configure tests, formatting, and local workflows.

**Acceptance:** Reproducible build; existing tests pass or failures are documented; capabilities mapped to milestones; major gaps identified; no functionality removed without justification.

**Deliverable:** Documented foundation and prioritized backlog.

## M1 — Deterministic simulation kernel

**Goal:** Execute a small synthetic scenario without AI.

Implement controllable simulation time, authoritative world state, event scheduling and ordering, action validation, deterministic transitions, seeded randomness, structured events, and a minimal scripted controller.

**Acceptance:** A synthetic scenario completes; invalid actions do not mutate state; identical inputs and actions reproduce equivalent outcomes; time can pause and step; core runs without model API or web interface; invariants have automated tests.

**Deliverable:** Deterministic, headless simulation engine.

## M2 — Airport and aircraft operations

**Goal:** Model a small but complete operational lifecycle.

Define topology, runway and taxiway resources, aircraft states, simplified ground movement, arrivals and departures, gates or stands where applicable, modeled conflicts, and deterministic coordination.

For the first real-world airport model, evaluate FAA airport-diagram GIS data and OpenStreetMap for PDX coverage, usable geometry, update cycles, and usage terms. Import suitable runway, taxiway, stand, and gate features into a versioned airport ground graph. Use source-specific adapters so the simulator consumes the same airport model regardless of the source, and keep import, topology validation, route selection, movement, and presentation separable. Record source identity, version or retrieval date, transformations, and limitations; mark inferred connections and missing features explicitly. Use official airport diagrams as a reference when validating the model. Data availability and connectivity must be verified, not assumed.

**Acceptance:** Multiple aircraft complete modeled arrival and departure lifecycles; allocation is explicit; conflicts are rejected; movement respects implemented topology; a scripted controller completes a synthetic period; events explain significant transitions. A sourced PDX ground model loads offline, identifies invalid or disconnected geometry, and supports at least one validated gate-to-runway route. Its provenance and inferred or missing connections are inspectable, and the simulation does not require a particular data provider at runtime.

**Deliverable:** Functioning synthetic airport simulation.

## M3 — Historical scenario reconstruction

**Goal:** Generate a plausible operating day from historical data.

Select one airport; assess sources, terms, and coverage; import movement records; normalize timestamps and identifiers; reconstruct demand; explicitly generate missing details; serialize the scenario.

**Acceptance:** Import one historical day; execute it offline; distinguish source data and assumptions; handle incomplete records predictably; deterministic baseline completes or explicitly reports unresolved constraints; scenario is shareable and reproducible.

**Deliverable:** First historical scenario.

## M4 — Agent runtime

**Goal:** Support interchangeable AI and deterministic decision policies.

Define observation and action schemas, agent registration and roles, provider adapters, permissions and deadlines, decision recording, invalid output and failure handling, and rule-based and AI execution.

**Acceptance:** An AI agent controls a modeled responsibility; deterministic and AI policies run the same scenario under identical validation; failures do not corrupt state; decisions and effects are inspectable; usage and cost recorded where available.

**Deliverable:** Provider-independent agent experimentation runtime.

## M5 — Autonomous airport coordination

**Goal:** Coordinate all currently modeled operations using AI agents.

Implement operational roles, communication, scoped shared observations, resource coordination, conflict handling, centralized and specialized strategies, fallback behavior, and complete-period evaluation.

**Acceptance:** Agents coordinate all modeled responsibilities and complete a scenario without manual intervention; failures, rejections, and unresolved operations are recorded; modeled constraints cannot be silently bypassed; at least two strategies and a deterministic baseline can be compared.

**Deliverable:** First end-to-end AI-managed airport experiment.

## M6 — Observation and replay

**Goal:** Make simulations understandable and debuggable.

Implement airport visualization, aircraft and resource state, controls, agent actions and communications, event timelines, action replay, snapshots if needed, and experiment metadata.

**Acceptance:** Observe a running simulation; inspect important agent decisions; replay completed runs without model calls; separate simulation and UI state; interface works with deterministic and AI runs.

**Deliverable:** Interactive observation interface.

A minimal visualization can be implemented earlier; this milestone is the complete observation and replay capability.

## M7 — Evaluation and reporting

**Goal:** Turn simulations into measurable experiments.

Define metrics and run manifests; record model and scenario configuration; compare deterministic baselines; produce structured reports; support repeated trials; summarize failures; export machine-readable results.

**Acceptance:** Compare runs on identical scenarios; document metric definitions; measure model costs and execution time; include failed and incomplete runs; regenerate reports from artifacts; distinguish observed results from simulation assumptions.

**Deliverable:** Reproducible experiment and evaluation workflow.

Basic metrics and metadata should exist earlier; this milestone completes the workflow.

## M8 — Voice and simulated radio

**Goal:** Support communication experiments.

Implement structured communication events, text realization, speech synthesis, optional speech recognition, modeled latency and errors, playback, and evaluation of communication failures.

**Acceptance:** Agents exchange structured messages; audio can be generated from recordings; errors are observable; voice can be disabled without affecting the core; application cannot transmit on real aviation radio.

**Deliverable:** Simulated aviation communications layer.

## M9 — Disruptions and advanced scenarios

**Goal:** Test coordination under change.

Candidates include runway closure, aircraft delay, gate conflict, weather deterioration, ground equipment failure, agent communication failure, unexpected demand, and simulated emergency.

**Acceptance:** Introduce disruptions deterministically; record effects; let agents observe and respond; evaluate recovery; compare AI and baseline; reproduce failures.

**Deliverable:** Scenario and fault-injection library.

## M10 — Generalization and extensibility

**Goal:** Move beyond the initial airport.

Support multiple airport configurations, alternative adapters, documented agent and scenario interfaces, portable experiment packaging, contributor documentation, and measurement-led performance work.

**Acceptance:** Configure a second airport without core changes; add policies through documented interfaces; load scenarios independently; measure bottlenecks before optimization; external contributors can reproduce a reference experiment.

**Deliverable:** Reusable airport simulation and AI research platform.

## First major release — historical day experiment

Demonstrate one airport, one historical operating day, reconstructed demand, deterministic simulation and baseline, AI-managed operations, inspectable decisions, reproducible history, quantitative comparison, and documented limitations. Voice, detailed aircraft physics, advanced weather, and multiple airports may remain future work.

## Dependencies

```text
M0 Foundation -> M1 Kernel -> M2 Airport operations
                                  |       |
                                  v       v
                         M3 Historical   M4 Agent runtime
                                              |
                                              v
                                     M5 Coordination -> M7 Evaluation
```

M6 observation and replay develops incrementally from M1. M8 voice depends on structured communications. M9 disruptions depend on a stable simulation. M10 generalization follows a validated single-airport experiment.

## Research backlog

- **Agent architecture:** centralized versus specialized coordination; shared context; delegation latency; deterministic scheduling versus AI.
- **Simulation fidelity:** physical constraints that change behavior; necessary historical detail; assumptions that most affect outcomes.
- **Reliability:** stale or missing observations; partial failure; heavy traffic; safeguards outside the agent runtime.
- **Evaluation:** robust metrics; scoring incomplete operations; model nondeterminism; meaningful improvement over a baseline.

## Scope and definition of done

A feature should enable the next milestone, remove a demonstrated limitation, improve correctness or reproducibility, enable a meaningful experiment, or improve observability. Normally defer features that do none of these.

A milestone is done when its acceptance criteria are met, critical behavior has automated tests, limitations and architecture are documented, artifacts are reproducible, and no unexplained regression remains.

**Build one airport completely before building many airports partially.** The value is meaningful experiments, not the number of features or agents.


## Next playable increments (2026-11-26 discussion)

1. **One complete PDX flight.** Scheduled release at a gate, pushback, taxi,
   hold, takeoff, a simple circuit, landing, taxi-in and parking. Preserve one
   flight identity and inspectable event history throughout. First resolve the
   mapped stand/taxilane gaps and review runway crossings; the current K1 demo
   covers only a short connector and departure.
2. **A small PDX schedule.** Add another flight so runway occupancy, gate
   availability and waiting affect decisions. Verify contention and resource
   release before expanding geography.
3. **Second airport, with Seattle as the proposed candidate.** Import its geometry
   through the same pipeline and run PDX-to-destination with a simplified airborne
   leg and explicit departure/arrival handoff. This is a proposal, not implemented
   Seattle data or a realistic en-route model.
4. **Aircraft reuse across flights.** Arrive, occupy a gate, turn around, and become
   available for the next scheduled flight.

Keep airport queries and routing separate from model dialogue. Shared inspection
and route-validation functions can serve the app first and an MCP interface later.
A model selects or requests actions; simulation code validates and applies them.

### Progress after the public launch — 2026-12-01

The complete single-flight PDX round trip is now deployed with hourly Particle-1
decisions and replay between flights. The next increment has a headless
[two-flight baseline](two-flight-schedule.md): synthetic stands, timed lifecycle
stages, runway/surface ownership, explicit waits and reproducible decision replay.
Both flights finish; tests also retain blocked schedules as incomplete. A local
read-only timeline inspector now exposes phase changes, ownership, held decisions
and journal export through `SHADOW_TELEMETRY=operations`. The live
multi-flight world, second-stand geometry, map and scoped model integration remain
the next work. This does not complete the broader M2 acceptance criteria.

The headless baseline now also has a bounded agent benchmark. A first Particle-1
run matched its completion tick and resolved waiting, avoided blocked requests,
and replayed exactly. Next work is broader contention scenarios and integration
with aircraft movement on the airport map; this one fixture is not a general
scheduling evaluation.

A five-scenario, three-repeat Particle suite now compares against a resource-aware
scripted baseline. All twelve feasible runs completed, while all three impossible
runs stayed incomplete. Two runs finished sooner with more total waiting, nine
tied, and one finished later. See [recorded results](live-model-tests.md#repeated-scenarios-and-stronger-baseline--2026-12-03).
These results motivate explicit completion-versus-waiting objectives and a bounded
way to classify unresolved schedules before broader scenarios or map integration.

A local mapped playback path now joins those schedules to per-flight route
progress on the existing airport canvas, including a source-pinned C14 proposal.
The map accepts verified journals with geometry-derived timings and displays
resource blockers. This is recorded playback; live multi-flight agent jobs,
airborne holding patterns, segment-level ground occupancy and public deployment
remain separate increments.

Local `operations-live` now runs one bounded agent schedule against mapped
movement, with a server-owned clock and checkpoint-before-publication. Its first
Particle run parked both aircraft and matched the resource-aware baseline. The
public deployment is unchanged; physical holding patterns, segment occupancy,
separation and broader strategy evaluation remain future work.
