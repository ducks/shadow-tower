# Current implementation

This document records existing functionality. See [vision](vision.md), [target architecture](architecture.md), and [roadmap](roadmap.md) for intended direction.

Shadow Tower is one Rust process. Domain structures in `domain` describe observations, inferred aircraft state, airport geometry, transmissions, and snapshots; they do not depend on the web framework or a provider. `opensky` and `schedule` isolate external data, and `traffic` maintains tracks and derives simple phase changes. Observations are retained as observations, not changed by fictional radio.

The server polls traffic independently of the radio worker. A bounded queue periodically passes a traffic snapshot and recent conversation to an OpenAI-compatible model adapter, which decides whether to speak and selects an observed aircraft. The controller can stay silent; when it speaks, a second model call generates the pilot response. Responses must reference the relevant callsign and pass validation. Optional Piper or OpenRouter speech synthesis happens in the radio worker; the browser queues completed WAV or MP3 files in order. Neither slow inference nor TTS blocks traffic ingestion. HTMX serves controls, SSE carries snapshots, and Canvas draws aircraft and interpolated motion.

A local recording stores snapshots with aircraft, inferred state, schedule board, and radio audio references. Exact replay emits the recorded snapshots without querying models or traffic services. AI replay uses the recorded aircraft positions and generates a separate stream of new radio, without changing the input recording. The audio files are separate local artifacts, so keep the `audio` directory alongside the recording when moving it. AI replay timing and output depend on model and TTS latency; it is not deterministic generation. Exact replay preserves recorded ordering, but playback speed is currently fixed.

Live traffic data can be stale, incomplete, or inaccurate. Arrival/departure labels are heuristics and schedule matches are tentative. The controllable-arrival mode has a simple in-memory heading and movement model; it is not a realistic flight dynamics or safety simulator. Real movement is never treated as a response to fictional instructions. A meaningful controller benchmark would need richer controlled simulation and measurable outcomes. The local server lacks authentication and must not be exposed without independent access controls.

## Simulated flight persistence

Each controllable arrival gets a UUID, an independent SQLite flight row, and an ordered event history. State checkpoints and event writes run through a storage module on Tokio's blocking pool, serialized through a connection. Each heading assignment and its event are committed in one transaction before the simulated flight changes. Controller and pilot transmissions are recorded separately before display. A failed write pauses simulated movement. The database records simulated flights only; OpenSky observations remain separate immutable observations.

History is durable across restarts, but the runtime does not yet resume an old flight or record every position as an event. A restart creates a new flight. The database does not replace session recordings for replay, and event timestamps currently use simulation ticks rather than a wall-clock time. Additional work is needed for broader flight lifecycles, recovery, data retention, real-world validation, and any safety-critical use.

## Shared world and departure pilot

The in-process `World` owns the airport geometry, traffic tracker, schedule, active simulated arrivals, and departure runway/flight state. The existing lock serializes updates, and the UI and controller derive their snapshots from that state. This is an initial consolidation: historical observations, simulation engines, and recording still have separate responsibilities, and a process restart starts a new flight rather than recovering a running world.

Each departure creates a fresh pilot identity in the same database transaction as the flight; the ID is stored in the `flight_created` event. Its flight-scoped radio history is maintained in the world and the radio events are persisted in the flight history. The controller request receives the airport-wide traffic view; the pilot request receives its own aircraft, its identity, runway status, and only its flight's recent radio. Aircraft and event content remain untrusted model input. At initial climb, the departure can enqueue one cockpit reaction to a separate bounded worker. It receives only that flight’s pilot identity, aircraft state, and flight-scoped history; the resulting line is stored as a `cockpit_transmission` event and never added to tower radio or controller context. The worker uses the pilot voice without radio effects. Snapshots preserve the separate cockpit channel for exact replay. There is no multi-person cockpit conversation or independent scheduled behavior yet. Arrival-mode pilots do not yet have durable individual identities. No model state is assumed to persist between requests.

## Departure scenarios and OpenAP

The departure mode models one aircraft holding for an AI-generated clearance and pilot readback, then following either a scripted trajectory or a deterministic climb from the sibling `openap-rs` crate. Shadow Tower projects the OpenAP distance along a runway heading and ends the current scene at 1,000 m above its assumed runway elevation. Turns, return, landing, ground movement, and airport resource conflict resolution are not modeled. The scenario selector can switch departure types or return to the original session; OpenAP requires a configured external data directory.

Flight creation records trajectory provenance and the requested and resolved aircraft types. This history and recorded snapshots support inspection and playback, but they do not yet provide deterministic action replay, a headless kernel, or a general scenario format.

## Departure transition kernel

`kernel::DepartureState` computes takeoff-clearance proposals and explicitly timed departure steps without model, database, network, or web dependencies. The server persists an accepted clearance or a flight checkpoint before replacing the live state. The kernel returns typed transition events; step events are not yet a durable replay log. The server still owns the clock, movement projection, and orchestration, and arrival actions are not yet routed through this kernel. This is a narrow extraction, not a complete headless simulation or action replay.
