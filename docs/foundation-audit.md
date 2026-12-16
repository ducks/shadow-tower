# Foundation audit

Updated 2026-12-16 against the live rolling operations implementation. This is an
inventory of implemented boundaries and remaining gaps, not certification that
all roadmap milestones are complete. See [current implementation](current-implementation.md)
for feature history and [live rolling operations](live-rolling-operations.md) for
the latest runnable experiment.

## Existing pieces

| Area | Current implementation | Remaining gap |
|---|---|---|
| Core and time | `crates/sim-core` provides pure proposals, ordered records, replay, exclusive resources and an optional scheduler. `operations::AirportModel` runs headlessly with explicit ticks. | Legacy `world`/`server` and operations modes remain separate hosts; no unified recovery of a running world. |
| Airport operations | Multi-flight departures, arrivals and return scenarios; explicit stands/runway ownership; mapped segmented reservations and occupancy; rolling departure/arrival taxi with braking buffers. A separate headless section experiment detects opposing-traffic cycles and resolves a configured passing-bay fixture. | Rolling return flights, live rerouting/opposing-traffic resolution and controller-issued ground stops are unsupported. |
| Geometry and movement | Configured airport packages, sourced OSM geometry, FAA pavement adapter, reviewed PDX routes, procedure departure geometry and independent arrival profiles. | Aircraft envelopes and movement assumptions are illustrative; no enforced airborne separation or general physical collision model. |
| Controllers | Scripted and OpenAI-compatible controllers use engine validation. Graph observations and a configurable action catalog expose supported permissions and blockers. Runs have explicit budgets and terminal failures. | No general role-registration/authority framework or demonstrated autonomous coordination of all airport responsibilities. |
| Persistence | Legacy simulated flights and decisions use SQLite. Live operations sync incremental evidence before publication and atomically write final benchmark checkpoints. | Recovery exports a journal; it does not resume live control. Legacy flight history is not a complete generic action journal. |
| Replay and evaluation | Operations journals verify accepted records and held requests. Bounded benchmarks compare deterministic policies with model runs and retain decisions, usage and failures. | Broader repeated evaluation, schema evolution and a full historical-day experiment remain open. |
| Presentation | Axum, local HTMX/Canvas assets, legacy SSE, mapped playback and a shared read-only live operations page. | Live operations is a bounded run, not an ongoing traffic-demand service; viewer controls do not seek or reset it. |
| Scenarios and data | Versioned airport/scenario inputs, synthetic schedules, configured procedures and source provenance load offline. | No reconstructed historical operating day, complete second-airport demonstration or aircraft reuse across scheduled flights. |
| Radio | Validated controller/pilot exchanges, optional cockpit channel and Piper/OpenRouter speech in legacy modes. | The newer operations controller is not a full migration of the legacy radio and pilot lifecycle. |

## Roadmap assessment

- **M0–M1:** A reusable headless kernel, deterministic policies, rejection/replay
  tests and a portable Cargo dependency on published `openap-rs` now exist.
  Preserve these boundaries while integrating remaining legacy behavior.
- **M2:** Small mapped multi-aircraft schedules complete with explicit resources.
  This is bounded evidence; it does not validate an entire airport's operations.
- **M3:** Historical-day reconstruction remains unimplemented.
- **M4–M5:** Interchangeable controllers and recorded bounded experiments exist;
  generalized roles and multiple coordination strategies remain incomplete.
- **M6–M7:** Live observation, playback, verified action replay and baseline
  comparisons exist. Full experiment/reporting workflows remain incremental.
- **M8:** Optional speech exists in legacy modes; comprehensive communication
  experiments and integration with multi-flight operations remain open.
- **M9–M10:** Failure-path tests and configurable airport inputs are foundations,
  not completed disruption libraries or demonstrated multi-airport generalization.

## Verification and next boundaries

On 2026-12-15, `cargo test --workspace --release --locked --offline --quiet`
passed 135 Rust tests and one doctest. `python3 tests/test_live_recovery.py`
also passed. HTTP/browser suites were not rerun in that audit; their last recorded
validation is documented with the December 13 live trial.

Prioritize complete, inspectable increments: reliable evidence recovery, explicit
handling of unresolved traffic, and experiments that expose a concrete limitation.
Keep model decisions outside pure transitions, persist evidence before publishing,
and preserve configured geometry and replay compatibility. Do not infer a need to
rewrite working legacy modes merely because their host differs from operations.
