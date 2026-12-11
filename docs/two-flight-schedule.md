# Two-flight resource-coordination baseline

The `operations` library module runs multiple aircraft through a deterministic,
headless lifecycle: stand, pushback, taxi out, hold short, takeoff, circuit,
landing, runway exit, taxi in and parking. It uses the same `shadow-sim-core`
proposal/replay boundary as the existing departure kernel. The public PDX demo
still runs its single aircraft; this experiment is not deployed or wired to its
map, radio worker or SQLite history.

## Run and inspect

```sh
cargo run --example airport_schedule -- --output /tmp/two-flight-run.json
cargo run --example airport_schedule -- --replay /tmp/two-flight-run.json
```

The output file must not already exist. `--scenario FILE` accepts a version-1
scenario such as `config/two-flight-schedule.json`; `--until 1000` bounds the run.
An incomplete run returns a nonzero exit status, but still saves its journal when
requested. Inspect its held decisions and final ownership instead of treating a
deadlocked or truncated run as successful.

The bundled scenario has two synthetic stands and one runway. Flight B departs
first and returns while A still occupies B's destination stand. B waits eight
ticks for that stand. Once A has pushed back, B can land. A then reaches the
runway and waits two ticks for B to finish its runway exit. Both flights park
at tick 44, at opposite stands, and the runway and shared surface are released.
Each flight needs five independently accepted permissions.

These are illustrative logical ticks and synthetic resources, not a second
surveyed PDX stand or measured aircraft performance. Changing release ticks and
stage durations changes contention. The example does not claim a physically
flyable airborne hold or realistic taxiway separation.

## Local timeline inspector

From the repository root, run:

```sh
SHADOW_TELEMETRY=operations SHADOW_LISTEN=127.0.0.1:8097 cargo run --bin shadow-tower
```

Open `http://127.0.0.1:8097`. The inspector computes and verifies the scripted
run at startup, then serves immutable checkpoints and its journal. Scrub or play
the timeline to inspect stand, surface and runway ownership, each flight's phase,
and accepted or held clearances. Select a phase segment to jump to its start;
filter the decision history by flight. Tick 14 shows B waiting for A's stand,
tick 25 shows A waiting for B's runway exit, and tick 44 shows both parked.
Each tick shows the state after all decisions at that tick.

Download the journal and replay it using the CLI above. This mode does not start
the live world, model workers or SQLite store. Playback controls only change the
browser's selected tick; the server exposes no clearance or reset controls.

Set `SHADOW_OPERATIONS_SCENARIO` to a scenario JSON file and
`SHADOW_OPERATIONS_UNTIL` to a logical tick horizon (default 1000) to inspect a
different run. Restart the local process after changing configuration. The viewer
allows up to 32 flights, a 1 MiB scenario file and a horizon of 0–10000 ticks.
Blocked or truncated runs are labeled incomplete. Timelines represent phases,
not geographic positions, and this inspector is separate from the public demo.

## Resource and action contract

- Each scheduled flight occupies its origin stand from tick zero. Pushback
  requires its release tick and the shared surface resource. The origin stand
  is released only when pushback finishes; the surface remains reserved while
  waiting for taxi permission and until reaching the hold-short queue.
- Takeoff clearance reserves the runway. Timed takeoff completion releases it.
  Circuit completion stops at the landing-permission boundary.
- Landing clearance acquires the destination stand and runway atomically. If
  either is busy, neither changes. The runway stays reserved through landing,
  waiting for taxi-in permission, and the runway-exit stage.
- Taxi-in permission also needs the shared surface. Finishing the exit releases
  the runway; parking releases the surface and retains the destination stand.
  Parking is terminal; no turnaround or automatic stand release is implied.

`AirportModel` accepts typed `Clear` actions and explicit `Advance` actions.
Movement deadlines are derived from accepted permissions and scenario durations;
a controller cannot release the runway with an arbitrary “vacated” assertion.
`Advance` processes due transitions in `(deadline, flight ID)` order, preserves
their actual ticks even when the caller advances in a large jump, and stops at
every unaccepted permission boundary. A clearance is rejected if due movement
has not first been advanced. The core rejects backward time. Checked arithmetic
rejects overflow without partially applying a clearance or resource change.

Callers persist a proposed record before installing its replacement state. State
fields are private, and experiments reconstruct their initial state through
validated scenarios rather than deserializing arbitrary resource ownership.

## Policy, evidence and replay

The scripted policy advances to the next movement deadline or scheduled release,
then tries pending clearances in stable flight-ID order. It retries held requests
when another event occurs. This ordering is deterministic, but is not an
optimization or fairness guarantee. There is no AI or external service in this
baseline.

The version-1 journal contains the full scenario, accepted actions and ordered
events, plus held attempts with the blocking resource and its owner. Accepted
clearances record ticks spent waiting since eligibility. Replay recomputes both
accepted transitions and held decisions and checks their recorded outcomes.
The CLI verifies replay equality before writing a new experiment. Preserve the
source revision with research artifacts; journal version 1 does not promise
compatibility with future changes to transition semantics or supply state hashes.

Tests cover contention, phase/readiness validation, atomic multi-resource
acquisition, discardable proposals, runway retention through exit, same-tick
ordering, stalled/short runs, arithmetic overflow and altered journals. They also
check all resource owners after every transition across several release schedules.

## Next integration

To put two flights on the existing map, first give each live flight its own
movement/permission state and route assignment, then route shared resource
decisions through this transition boundary. A second real stand needs sourced,
reviewed geometry. Model jobs must carry flight identity and observe shared
ownership; accepted decisions still need persistence before movement. The current
single surface resource deliberately serializes all ground movement. Replacing
it with route-segment resources, physical separation, go-arounds, arrival holding
patterns and realistic performance requires additional modeling and tests.

## Agent versus baseline benchmark

`airport_agent` runs the scripted baseline and then lets a model select an ordered
subset of pending clearance requests for the identical scenario and horizon.
The model receives the current phases, ownership, release ticks, durations and
recent attempts. Omitted requests wait. Movement and release events advance time;
if no event remains, waiting advances one tick. The engine validates every request
and retains resource conflicts in the same replayable journal as the baseline.
The model cannot move aircraft, edit ownership, invent routes or advance time.

Configure an OpenAI-compatible chat-completions provider using the existing
`SHADOW_LLM_ENDPOINT`, `SHADOW_LLM_MODEL`, and optional `SHADOW_LLM_KEY` environment
variables. `SHADOW_LLM_MAX_TOKENS` defaults to 1024 (range 128–4096).

```sh
cargo run --example airport_agent -- \
  --output /tmp/two-flight-agent.json --max-calls 16 --until 1000
```

`--scenario FILE` overrides the bundled fixture. An output path is required and
must not exist; it is reserved before any provider calls. Calls default to 32
(maximum 100), with a 45-second timeout per request and no automatic retries or
provider fallback. Scenario limits are 32 flights and a 10000-tick horizon.
Provider failures, malformed decisions, exhausted budgets and unfinished runs
remain incomplete; the CLI saves evidence and returns a nonzero exit status.
Artifacts are written at normal termination, not incrementally crash-recovered.

The report contains both journals and metrics, the exact instruction, observations
and replies, provider model/configuration, and successful raw provider responses
(including usage when supplied). It does not include the API key. Keep a source
revision with reports. To replay either journal without any model calls:

```sh
python3 - <<'PY'
import json
from pathlib import Path
report = json.loads(Path('/tmp/two-flight-agent.json').read_text())
with Path('/tmp/agent-journal.json').open('x') as file:
    json.dump(report['benchmark']['agent_journal'], file)
PY
cargo run --example airport_schedule -- --replay /tmp/agent-journal.json
```

Compare completion first, then final logical tick, accepted clearances, resolved
wait ticks and held requests. Resolved waits count only clearances actually
accepted: a stalled run with zero resolved waits is not an improvement. Held
requests count engine rejections, not voluntary omissions. An agent can avoid
repeatedly requesting a busy resource without making either aircraft finish
sooner. Invalid response counts and provider failures are recorded in exchanges
and stop reasons; they are not resource holds. This is a small synthetic scenario,
not evidence of general scheduling superiority or realistic traffic separation.

Offline checks exercise exact baseline equivalence, held requests, invalid
responses, provider failure, waiting budgets and the real HTTP adapter:

```sh
cargo test --test operations_benchmark --locked
cargo build --example airport_agent --locked
python3 tests/mock_operations_agent.py
```

### Repeated scenario suite

Benchmark report version 2 retains the original baseline and adds
`resource_aware_baseline` / `resource_aware_journal`. The latter preflights each
pending request through the same pure transition function, in stable flight-ID
order, and skips busy resources. Successful proposals become actual clearances;
failed probes do not become submitted requests. This removes avoidable rejections
without adding lookahead, changing movement rules or optimizing priority. Use
this stronger baseline for performance comparisons. Both baselines and the agent
are replay-verified before reports are written.

`config/benchmarks/suite.json` fixes five scenarios and three repeats each:
original, simultaneous releases, later release, a three-flight stand cycle, and
an impossible schedule with two terminal flights requiring stand A. Since parked
flights never release their destination stand, both cannot complete that last
case. Expected completion is evaluation metadata; it is not sent to the model.
The same prompt, temperature, provider configuration, 120-tick horizon and
24-call limit apply to every run. No tuning or retries occur between repetitions.

```sh
cargo build --example airport_agent --locked
python3 tools/benchmark_operations.py \
  --output /tmp/airport-benchmark-suite --workers 2
```

The output directory must be new. It holds copied scenarios, individual artifacts
and logs, an incrementally updated `summary.json`, and source/binary fingerprints.
The runner accepts a different `--suite FILE`; repeats and bounds live in that
manifest. `--workers` controls one or two concurrent independent runs. Each run
is a fresh process with no model conversation history from earlier runs.

Inspect failures as well as successful runs. An impossible schedule remaining
incomplete verifies enforcement, not necessarily that the agent diagnosed it.
The current response contract has no explicit impossibility declaration; waiting
may continue until the call limit. Compare final ticks and waiting only among
completed runs, and report bounded incomplete outcomes separately. Three repeats
per case are a small consistency check, not a statistically robust benchmark.

## Two flights on the airport map

The local `operations-map` mode reuses the airport canvas and traffic board with
independent route-backed aircraft. It plays a verified journal; it does not make
live model calls or run the public demo's radio/SQLite workers.

```sh
SHADOW_TELEMETRY=operations-map SHADOW_LISTEN=127.0.0.1:8098 \
  cargo run --bin shadow-tower
```

Open `http://127.0.0.1:8098`. The default is a resource-aware scripted schedule.
Browser pause/restart controls are local. Playback starts at the first accepted
clearance, skipping initial idle time; Restart returns to that same point. `/operations/scenario` exports the exact route-derived scenario;
`/operations/journal` exports the loaded replayable journal. No write controls
are exposed by this mode.

To generate an agent run for the mapped geometry:

```sh
SHADOW_MAP_EXPORT=/tmp/mapped-scenario.json cargo run --bin shadow-tower
# Configure the model provider environment as described above.
cargo run --example airport_agent -- --scenario /tmp/mapped-scenario.json \
  --until 10000 --max-calls 24 --output /tmp/mapped-agent.json
SHADOW_TELEMETRY=operations-map SHADOW_LISTEN=127.0.0.1:8098 \
  SHADOW_MAP_JOURNAL=/tmp/mapped-agent.json cargo run --bin shadow-tower
```

`SHADOW_MAP_JOURNAL` accepts a benchmark artifact's agent journal or a standalone
journal. Loaded scenarios must exactly match the map's derived durations and
assignments; the earlier synthetic benchmark journals cannot be placed on these
routes. Export refuses to replace existing files. A benchmark artifact is labeled
“Recorded agent schedule”; a standalone journal is labeled “Recorded schedule.”
These labels describe the supplied artifact, not cryptographically authenticated
model provenance.

`SHADOW_MAP_CONFIG` defaults to `config/kpdx-multi-flight.json`. It configures two
flight IDs, origin/destination stands, releases, playback rate and per-stand route
files. The airport package still supplies the runway, circuit and landing
settings. One logical tick equals one simulated second. Phase durations are the
rounded-up route durations; takeoff includes lineup and the existing illustrative
climb. Resources release when those movement stages reach their endpoints.
Runway ownership is conservative through the entire takeoff stage, and through
landing and the complete A4 exit. The shared surface still serializes all taxi
movement. It is not a segment-level occupancy model.

C12 uses the existing pinned routes. C14 uses OSM parking-position way 1354785969,
short inferred apron connectors, and the shared taxi route. The connectors were
visually reviewed against the pinned OSIP 2024 C12/C14 apron image; generated
departure and taxi-in centerlines do not intersect the bundled runway polygons.
Rebuild them with `python3 tools/airports/pdx/build_c14_routes.py`. Sources and
limitations are recorded in the generated JSON. These are illustrative paths,
not surveyed procedures or aircraft-envelope checks.

Startup validates all phase joins (within one metre) and shared stand endpoints.
Tests check movement continuity, two distinct starting positions, completion,
runway retention during exit and rejection of journals with mismatched timings.
The map uses continuous configured movement between recorded decisions; waiting
for landing still pauses an aircraft at the circuit endpoint. There is no airborne
holding pattern, air separation, taxi-segment collision model or go-around yet.
The replay banner states that airborne waits pause in place. This remains local;
the deployed single-plane demo is unchanged.

### Scripted GIF review

With the local map running, capture a review GIF without screen recording:

```sh
node tools/capture_map.cjs --output data/reviews/pushback.gif
# Or select another range, with one frame per simulated second at 4 fps:
node tools/capture_map.cjs --start 1579 --end 1700 --output data/reviews/taxi.gif
```

Requires Node 22+ (built-in WebSocket), Chromium and ffmpeg. `CHROMIUM` can select
another Chromium executable. `--url` defaults to `http://127.0.0.1:8098`;
`--fps` defaults to 4 and `--step` to 1 simulated second. The default range starts
at the first accepted clearance and covers its pushback plus 15 seconds of taxi.
Actual playback speed is `fps × step`; captures are limited to 2000 frames.

The script launches a private headless browser, enters explicit `?capture=1`
mode, seeks each recorded frame, captures the map/traffic workspace and encodes
an endlessly looping GIF. Capture mode pauses automatic playback; it changes no
simulation state and makes no model calls. A `.gif.json` sidecar records capture
settings and the journal. Existing GIFs are not overwritten. Browser and temporary
PNG files are cleaned up afterward. These are visual review artifacts, not a
replacement for the movement and ownership tests.

## Live two-flight controller

`operations-live` runs one server-owned schedule and makes fresh model decisions
at its permission boundaries. It uses the benchmark's unchanged instruction,
request validation, provider transport and resource engine. Viewers poll the
current shared state; opening another browser does not create a flight or model
job. There are no viewer controls for resetting the live run or seeking its clock.

Configure the provider environment, build the binary, then use a new directory:

```sh
cargo build --bin shadow-tower --locked
SHADOW_TELEMETRY=operations-live SHADOW_LISTEN=127.0.0.1:8099 \
  SHADOW_MAP_RUN_DIR=/tmp/shadow-live-run-001 SHADOW_MAP_MAX_CALLS=24 \
  target/debug/shadow-tower
```

The run directory's parent must exist; the run directory itself must not. Existing
directories refuse startup, preventing accidental restart/reuse of a paid run.
`SHADOW_MAP_JOURNAL` must be unset. The listener binds before a controller worker
starts. A run starts once on server startup, regardless of viewers. It stops at
completion, the configured horizon or call budget, invalid/provider output, or
checkpoint failure. It does not loop, fall back, or automatically retry calls.
A stopped process does not automatically resume: its saved evidence remains for
inspection/replay. Start a new run explicitly with a new directory.

The server paces movement using the map configuration (normally 4×). Logical time
pauses at model decision points while a response is pending. A phase label shows
when it is waiting on the model, moving, complete or stopped. The browser's shared
clock is not independently playable. The existing recorded mode and GIF capture
remain available for reviewing the resulting journal afterward.

Before publishing a new checkpoint, the worker writes a temporary file, syncs it,
atomically replaces `checkpoint.json`, and syncs the directory. An observer failure
prevents further controller calls. During movement, deterministic frames are
sampled between saved event boundaries; the journal endpoint may already contain
the next persisted movement boundary while the display catches up. No future
controller decision is requested before that animation reaches the boundary.
The full state, observations, replies and bounded provider bodies are retained;
credentials are excluded.

At normal termination `checkpoint.json` contains the full benchmark artifact,
including both baselines, agent journal and provider evidence. Load that file in
`operations-map` using `SHADOW_MAP_JOURNAL` to review it. Intermediate checkpoints
contain `agent_journal`, `exchanges` and provider evidence at the top level;
extract `agent_journal` or use `GET /operations/journal` for standalone replay.
The last successfully committed file remains available after storage failure.

Offline verification:

```sh
cargo test --workspace --locked
cargo build --bin shadow-tower --example airport_schedule --example airport_agent --locked
python3 tests/mock_live_operations.py
python3 tests/mock_operations_agent.py
```

The live checks cover full completion and exact journal replay, frozen time while
waiting for a provider, multiple viewers, denied write controls, call caps,
HTTP/invalid-response failures, failed checkpoint publication, and refusal to
reuse an existing run directory. This is still the coarse shared-surface model
with assigned routes and paused airborne waits, not a physical separation model.
