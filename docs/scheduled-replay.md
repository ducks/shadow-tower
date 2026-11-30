# Scheduled AI flights with replay between runs

This optional broadcast program separates wall-clock scheduling from aircraft
movement. A fresh AI-controlled round trip replaces the previous recording only
after it reaches the stand. Between fresh runs, every viewer watches the same
repeating recording, without model or speech-generation calls.

## Configuration

Configure the normal departure circuit, landing, arrival taxi, and model endpoint,
then add:

```sh
export SHADOW_BROADCAST_INTERVAL_SECONDS=3600
export SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS=900
```

The interval accepts 60–86,400 seconds. For example, 900 means every quarter hour,
1,800 every half hour, 3,600 hourly, and 86,400 daily at midnight UTC. Slots align
to multiples of the interval since the UTC epoch, not the process start time.
Other intervals are allowed; this is an interval scheduler, not a cron/time-zone
expression parser. Leaving the interval unset disables this mode entirely.

The live-run timeout accepts 15–3,600 wall-clock seconds and defaults to 900.
Choose a timeout long enough for your simulation speed and provider latency.
`SHADOW_DEPARTURE_STEP_SECONDS` continues to control movement speed independently.
A run is never interrupted merely because it passes a scheduled slot: missed slots
are skipped, and the next future slot is selected when the run ends. Replays can
be interrupted at a slot boundary to start the next fresh flight.

This mode requires the full clearance-gated departure/circuit/landing/arrival
scenario and a configured model. Scripted ground/tower policies and
`SHADOW_TURNAROUND_SECONDS` are rejected to prevent ambiguous ownership or
unexpected continuous model spending. Public deployments should also set
`SHADOW_VIEW_ONLY=1`.

## Lifecycle and failure behavior

- With no saved broadcast or bootstrap schedule, the first flight starts immediately
  to create one. Its next slot is saved to `broadcast-bootstrap.json` before model
  workers start. Restarting before that slot waits without another paid attempt.
- A completed, parked flight is saved to `SHADOW_DATA_DIR/broadcast-session.json`
  using a temporary file, file sync, and atomic rename. The previous recording is
  retained if the new recording cannot be saved. The manual `session.json` is
  untouched.
- Playback repeats until the next slot. Recorded positions, permissions,
  transcripts, and existing audio URLs are reused. Each loop changes the display
  generation so the browser resets its playback/audio queue.
- Restart before the next slot resumes replay from the beginning, without
  creating another flight row or calling a model. If the saved slot is already
  due, startup begins one fresh flight. It does not replay missed live runs.
- At a scheduled start with an existing archive, the next slot is persisted
  before controller work begins. Restarting an interrupted fresh run normally
  returns to the last good replay until that persisted slot.
- A live run that reaches its timeout falls back to the previous recording and
  schedules the next future slot. With no good recording yet, the page waits until
  the next slot. Provider errors can retry within that live window; timeout is a
  time bound, not an API dollar/request budget. Use a provider key spending limit.
- Corrupt, oversized, incomplete, mixed-flight, or wrong-airport/scenario caches
  fail startup rather than silently triggering a new paid flight. Archives are
  limited to 3,600 frames and 64 MiB. Treat the archive as local trusted data;
  validation does not re-run every historical model decision.
- Persistence failures that prevent saving a new start/retry schedule pause the
  program. Flight-history storage failures also retain the existing pause-on-error
  behavior. Inspect the service log before resuming.

Before the first successful recording exists, the bootstrap schedule also persists
timeout/retry slots. Invalid or unwritable checkpoints fail closed. Once a completed
archive exists, its schedule takes precedence over the bootstrap file. This assumes
one server process owns the data directory; it is not a distributed lock. Archive
compatibility checks use scenario ID and airport identity, not a hash of every
asset. Give materially changed scenarios new IDs, and deliberately archive/remove
an incompatible recording before starting them.

Private operators may pause/start the program. A pause suspends the scheduler;
wall-clock deadlines continue, so resuming may immediately start a due slot or
expire a paused fresh run. Other session/scenario controls return 409 while this
mode owns the session. Public mode still rejects all controls with 403.

## Viewer and state interface

The page prominently labels `LIVE AI FLIGHT`, `REPLAY` with the recording time,
or waiting for a fresh flight, plus the next scheduled run and any fallback error.
Displayed dates use the viewer's local time zone. This remains a fictional
simulation; “live” means currently generated simulation decisions, not real air
traffic.

Snapshots expose optional `broadcast_program` metadata: `phase`,
`interval_seconds`, `recorded_at`, `next_live_at`, and `last_error`. Older recordings
without this field still deserialize. Replay does not create flight events or
claim new decisions were generated. A recording is a sampled playback, not a
re-execution of the model or a bit-exact wall-clock trace.

Back up the broadcast archive with SQLite and any referenced audio files. The
archive retains only the latest successful flight; SQLite still accumulates fresh
flight histories and needs an independent retention policy. No service, DNS, key,
or public deployment is provisioned by enabling this feature.

## Validation

`cargo test --workspace --all-targets` checks configurable slot scheduling,
missed-slot behavior and non-overlap. `python3 tests/mock_broadcast.py` exercises
interrupted bootstrap and timeout recovery, checkpoint failures,
an actual complete model-controlled flight with a local mock provider, repeated
zero-call replay, restart recovery, a scheduled fresh attempt, timeout fallback,
last-good archive preservation and corrupt-cache rejection. No paid provider calls
are needed for these tests.
