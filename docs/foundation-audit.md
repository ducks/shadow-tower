# Foundation audit

Status: initial audit, with the first departure transition slice now extracted, of the current prototype against [the roadmap](roadmap.md). The roadmap describes goals; the source remains authoritative for implemented behavior.

## Existing pieces

| Area | Current implementation | Gap |
|---|---|---|
| World and time | `world::World` holds airport, tracker, flights, departure and communication state. `server::clock` drives a one-second Tokio interval. | Simulation control and transitions remain coupled to the web server and wall clock; no headless step interface or event scheduler. |
| Movement | `simulation::Arrival` updates headings and altitude; `departure` supplies scripted or OpenAP-derived climb frames. | No complete flight lifecycle, ground topology, resource arbitration, or general aircraft performance interface. OpenAP supplies scalar climb rows; Shadow Tower projects them geographically. |
| Actions | Model responses are parsed and validated in `agents`; the server records and applies supported simulated instructions. Departure waits for takeoff clearance and acknowledgement. | Validation and mutations are coupled to the radio/server flow. There is no common typed proposal/accept/reject interface or deterministic policy that exercises the same interface. |
| History | SQLite stores simulated flights, checkpoints, and ordered events; departures record trajectory provenance. | Events are not a versioned complete action log; position history and deterministic execution inputs are not persisted. Restart starts a new flight. |
| Replay | Recorded snapshots and communications can be played back without model calls. AI replay generates new dialogue over recorded positions. | Snapshot playback is not action replay and cannot establish deterministic simulation reconstruction. |
| Agents and radio | OpenAI-compatible model adapter, structured response checks, bounded radio and cockpit workers, optional local or hosted speech. | No general role/authority system, interchangeable policy interface, model usage accounting, or independent simulation core. |
| Scenarios | Synthetic flights, a small fictional schedule, departure modes, and a web scenario selector. | No portable versioned scenario or scheduled flight-plan lifecycle. Historical demand is inspiration, not a reconstructed day. |
| Presentation | Axum, HTMX, Canvas, SSE, recording controls, local static assets. | UI and simulation orchestration share server code. The app currently needs a sibling `openap-rs` checkout at build time. |

## Roadmap assessment

- **M0:** Partially complete. Tests, development workflow, and architecture descriptions exist; complete the audit, define an initial action/event contract, and address the sibling-path dependency before calling builds portable.
- **M1:** Not complete. Movement methods can be tested without AI, but there is no standalone deterministic kernel, controlled stepping, common validation, or action replay.
- **M2–M5:** Early elements exist, but none of the complete airport, historical-day, interchangeable-agent, or autonomous-coordination acceptance criteria are met.
- **M6 and M8:** Useful visualization, snapshot playback, AI text, and optional speech exist. Action replay, structured communication authority, and communication experiments remain future work.
- **M7, M9, M10:** Not implemented as roadmap milestones.

## Proposed first kernel slice

1. Define a small typed departure state and command for granting takeoff clearance; distinguish proposed and accepted actions.
2. Make stepping explicit: given the current state, a fixed simulation tick, and an accepted action, produce the next state and structured transition events without network, database, or model calls.
3. Keep airport projection and OpenAP data behind the existing adapters. The first slice need not model taxiways or build a general scheduler.
4. Exercise the same transition from a deterministic test harness and the existing server. Verify rejection leaves state unchanged, repeated identical inputs produce equivalent outcomes, and the existing radio and UI flow still work.
5. Add action recording and replay only after the transition contract is stable; current snapshot playback remains available.

The first timing and clearance slice is now implemented in `kernel`; movement projection and orchestration remain in the server. The slice is an incremental extraction, not a second runtime or a promise of complete airport simulation. Preserve existing user-visible scenarios and radio while the new boundary is proven.

Update (2026-11-26): the sibling-path build dependency noted above has been replaced by the published `openap-rs` 20261126.0.0 crate. OpenAP data remains a separately supplied runtime input for that optional departure mode.
