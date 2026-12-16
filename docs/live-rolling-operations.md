# Live operations with rolling taxi

`operations-live` supports mapped segmented-surface scenarios, including rolling
independent departures and arrivals. One server-owned controller run serves all
viewers. Reads cannot issue decisions, seek the shared clock or reset the run.
Controller waiting freezes simulation time, including airborne holding positions;
this is paced simulation, not a continuous real-time aviation model.

## Run offline first

Build `cargo build --release --locked`, then choose a new run directory:

```sh
SHADOW_TELEMETRY=operations-live \
SHADOW_MAP_CONTROLLER=scripted \
SHADOW_MAP_CONFIG=config/kpdx-following-arrivals.json \
SHADOW_MAP_RUN_DIR=/tmp/shadow-live-first-run \
SHADOW_MAP_MAX_CALLS=64 \
SHADOW_LISTEN=127.0.0.1:8112 target/release/shadow-tower
```

The scripted controller selects the first available non-hold permission in stable
flight order. With coarse legacy observations it submits a stable-order batch and
lets the engine reject conflicts. Its decisions use the same clearance validation,
publication and journal paths; no provider or API key is needed. The decision cap
also applies to scripted runs. The bundled eight-flight rolling scenario completed
with 30 decisions at tick 1646 in the offline live test. This policy differs from
the resource-aware benchmark's same-tick batching; do not equate their timings.

Set `SHADOW_MAP_CONTROLLER=model` (the default), `SHADOW_LLM_ENDPOINT`,
`SHADOW_LLM_MODEL` and any required `SHADOW_LLM_KEY` for a model run. Segmented
scenarios use the graph-aware instruction and action catalog. Defaults are 64
controller decisions and 1,024 output tokens per call; limits apply to one run,
with no automatic restart or fallback. Use a fresh `SHADOW_MAP_RUN_DIR` each time.
Provider errors, malformed responses, budget/horizon exhaustion, oversized
observations and resource deadlocks stop and label the run.

The scenario's `seconds_per_frame` and `frame_ms` control pacing. Provider latency
never advances ticks. Ground motion advances through each simulation second even
with accelerated presentation. Slow persistence/computation can slow wall-clock
playback; this is not a real-time deadline guarantee. A dedicated simulation
worker keeps baseline generation, disk sync and final replay verification off the
HTTP executor so `/state` remains responsive.

## Durable evidence and recovery

Before publishing each update, the worker writes and syncs new attempts, exchanges
and provider responses to `progress.jsonl`. Each batch has sequence numbers and
explicit offsets. Accepted records feed an incremental replay cursor; the live
publisher no longer rebuilds every historical map frame on each update. The
checkpoint and stream contain no API credential or endpoint URL.

`checkpoint.json` initially contains the scenario, instruction, catalog and
provider metadata. On termination it is atomically replaced with the complete
benchmark artifact, including baseline comparisons, provider responses and replay
verification. During a run, the checkpoint alone does **not** represent current
progress: the append log is required. Failed persistence halts publication and
further controller calls, leaving the last published state intact.

To export a stopped or interrupted run for verification:

```sh
python3 tools/recover_live_operations.py /tmp/shadow-live-first-run /tmp/live-journal.json
cargo run --release --example airport_schedule -- --replay /tmp/live-journal.json
```

The exporter uses a final checkpoint when present. Otherwise it reconstructs the
journal from complete ordered batches, ignoring only an unterminated final line.
Malformed complete batches, skipped sequences and inconsistent offsets are errors.
Recovery validates checkpoint/journal containers and requires integer versions,
sequences and offsets plus arrays of record objects. JSON booleans or floating-point
counters are rejected. Action and event semantics are checked by the Rust replay
command, not by the Python exporter.
Output must be a new file. The Rust replay verifies actions/events; incomplete
runs report an incomplete schedule after reconstruction. Recovery exports evidence;
it does not resume live control or repeat model calls. A synced batch may be ahead
of the last displayed frame when a process is interrupted.

For mapped playback, use the same map configuration, `SHADOW_TELEMETRY=operations-map`
and `SHADOW_MAP_JOURNAL` pointing at the final checkpoint or recovered journal.
Older recorded journals and non-segmented live scenarios remain supported.

## Validation

`tests/mock_live_operations.py --profile release --rolling` exercises the real
HTTP transport with a local provider. It checks the correct graph prompt,
completion of six departures and two arrivals, frozen ticks while a reply is
withheld, viewer independence, durable stream reconstruction, exact replay,
provider failure, malformed decisions, call limits and storage failure. Add
`--mode late_storage_error` to verify recovery after already-published movement.
`--scripted --mode normal` verifies the provider-free controller. Without
`--rolling`, the same suite checks the legacy two-flight path.

Build the binary and replay verifier before running those tests:

```sh
cargo build --release --locked --bin shadow-tower --example airport_schedule
python3 tests/mock_live_operations.py --profile release --rolling
python3 tests/mock_live_operations.py --profile release --rolling --mode late_storage_error
python3 tests/mock_live_operations.py --profile release --rolling --scripted --mode normal
python3 tests/test_live_recovery.py
node tests/live_rolling_operations.cjs http://127.0.0.1:8112
```

The [rolling opposing-traffic fixture](opposing-taxi.md#rolling-operations-detection)
demonstrates early termination and blocker reporting for stopped taxi cycles.
Ground-model limits still apply: no opposing-traffic deadlock resolution, live
rerouting, explicit ground-stop commands, or rolling return-flight support.
This is one bounded live experiment, not an ongoing traffic-demand service.

## Bounded Particle trial — 2026-12-13

Particle-1 completed all six departures and parked both arrivals at tick 1647,
matching the resource-aware baseline's completion tick and 1451 resolved clearance
wait ticks. It used 26 of 64 allowed calls with a 1024-token output cap, made no
rejected requests, and reported $0.03713779 in provider costs. Its 28 accepted
permissions include six airborne Hold acknowledgments; the baseline uses 22
movement permissions. The horizon was 6000 seconds, with presentation configured
at 15 simulated seconds per 50 ms. All three journals replay-verified, and the
incremental stream reconstructed the final agent journal exactly.

The eight-flight live page passed desktop/mobile and selected-aircraft checks
without browser exceptions. This is one successful integration trial, not a
reliability estimate or evidence of an advantage over the deterministic policy.
No public deployment changed. The run retains the exact binary hash and source
patch against the base revision; subsequent scripted-controller compatibility
and documentation edits do not change the model trial's recorded code.

Sanitized evidence: `docs/benchmark-results/2026-12-13-live-rolling-particle.json`.
Raw artifact directory:
`~/.local/share/shadow-tower/benchmarks/live-rolling-particle-20261213-094637/`.

Final local validation passed: 136 release workspace tests, strict workspace
Clippy and formatting; original and rolling live HTTP suites; late-write failure
recovery; both scripted modes; interrupted-log recovery; and desktop/mobile
browser checks of the live endpoint and saved Particle playback.
The recorded run is available locally at `http://127.0.0.1:8113`; replay makes no
new model calls. The completed live endpoint remains at `http://127.0.0.1:8112`.
