# Deploying Shadow Tower

Live on Pond at https://shadowtower.dev as of 2026-11-30 Pacific time:
hourly Particle-1 flights, replay between runs, public viewing and transcripts
without speech. The launch verification and pinned versions are recorded below.

**Launch target:** shared, view-only AI-controlled C12 round trips. Paid
Particle-1 is the tested preferred model. Optional scheduled replay runs a fresh
flight at a configurable interval and repeats the last completed recording between
runs, with explicit live/replay labels. See [scheduled replay](docs/scheduled-replay.md)
and [measured model usage](docs/live-model-tests.md). Scripted controllers remain
useful for local tests, but are not the requested public launch behavior.

## Decisions to make

- [x] Deploy on Pond with the shadowtower.dev apex pointing to 199.68.196.244.
- [x] Use one shared airport state that everyone can view. Visitor-specific
      simulations are outside this release.
- [x] Use hourly fresh AI flights with shared replay between runs.
- [x] Launch with transcripts only (`SHADOW_TTS_PROVIDER=none`).
- [ ] Decide whether to publish the repository with the demo and coordinate the
      launch with Advent of Jake.

A host must support a long-running Rust process, persistent writable storage and
HTTP streaming. Static hosting alone cannot run the current application.
Use one application instance initially: simulation state and event broadcasts
live in process memory. Multiple replicas would show different flights, and
sharing SQLite would not synchronize them.

## What works now

- C12 pushback, taxi to K1, takeoff, local circuit, landing, A4 exit and return
  to C12, with persisted clearance/readback gates.
- Bundled airport geometry and generated routes; no runtime map provider needed.
- Browser map, transcripts, server-sent events, flight history and recording/replay.
- SQLite history, with optional external model and speech integrations.

## Launch blockers

- [x] **Add server-enforced public viewing.** Set `SHADOW_VIEW_ONLY=1`:
      every `POST /control/{command}` returns 403 before any action. This is
      an instance-wide mode, not operator authentication; there is no browser
      override. Leave it unset only for a private/local development instance.
- [x] Add a viewer UI without scenario, pause/reset or recording controls.
      Zoom, pan, circuit preview, history and local audio remain available.
- [x] Add server-side repeat: set `SHADOW_TURNAROUND_SECONDS=30` for a
      30-second stand wait followed by a fresh flight and fresh clearances.
      Pause freezes the wait. All viewers share the loop; a page refresh
      does not restart it. Scheduled broadcast mode can instead resume its dedicated last-good recording after restart.
- [x] Package and test the runtime assets and a persistent data directory.
- [x] Configure HTTPS, streaming proxy behavior, process supervision and local backups.
- [x] Merge/review the intended release branches and identify a release commit.
      The shared loop and configurable engine build on the arrival/landing/circuit
      branches already merged into main. Include the public-view change in
      the chosen release commit.
- [x] Complete launch smoke checks through the actual public proxy (details below).

## Build and runtime package

Build a release binary on the target OS/architecture (or a compatible build
environment). Rust/Cargo and a C toolchain are build dependencies; SQLite is
bundled by the Rust dependency. The core demo does not require Python, Node,
a separate database service, Piper, FFmpeg or OpenAP data at runtime.

```sh
cargo build --release --locked
```

Ship:

| Item | Purpose |
| --- | --- |
| `target/release/shadow-tower` | Application executable |
| `web/` | Runtime static assets, including local HTMX |
| Persistent data directory | SQLite, recordings and optional audio |

Templates, prompts and default bundled configuration are compiled into the binary.
External airport packages load at startup via `SHADOW_SCENARIO`; deploy their
manifest and all referenced files together. See [airport packages](docs/airport-packages.md).
Changing them requires rebuilding. Static assets are served relative to the
**working directory**: run from the release directory containing `web/`.
Keep binary and assets from the same commit. Build tools under `tools/airports/`
are for regenerating data, not a server startup requirement.

- [x] Add the Docker runtime package and Pond NixOS service definition.
- [x] Run as a dedicated unprivileged user with write access to the data directory.
- [x] Verify the release artifact starts on the host without the source checkout.

### Pond package and service

`Dockerfile` builds the locked Rust workspace with pinned base images and ships
only the binary, static assets and CA certificates. The process runs as UID/GID
10002, with its writable data at `/app/data`. Build and export a release with:

```sh
docker build -t shadow-tower:20261130.0.0 .
docker save shadow-tower:20261130.0.0 | gzip -n > shadow-tower-20261130.0.0.tar.gz
```

Publish the archive with the matching GitHub release. Pond's
`services/shadow-tower.nix` pins both its SHA-256 and Docker image ID. Deploy that
configuration through the `pond-nix` repository's `make deploy` workflow, not
by copying application source to the server.

The container binds to host loopback port 3068; Caddy serves `shadowtower.dev`
with streaming responses and blocks control routes. State lives outside the
release at `/var/lib/shadow-tower`. The private, root-owned mode-0600 file
`/var/lib/shadow-tower-secrets/environment` contains only `SHADOW_LLM_KEY=...`;
it is provisioned separately and is never included in an image or Nix store path.

`shadow-tower-backup.service` takes an integrity-checked SQLite backup and copies
recordings and audio to timestamped directories under `/var/backup/shadow-tower`.
Its timer runs daily at 03:10 host time. Keep these directories private. Restic
includes that backup directory when the host's offsite credentials are configured.

For rollback, retain the previous NixOS generation and release artifact. Before
upgrading an existing database, run the backup service. If a schema change is
incompatible with the previous release, restore a matching backup into a separate
state directory and verify it before replacing live state. A first deployment
can be removed by reverting its Pond configuration commit and redeploying;
keep the persistent state and private credential file for recovery.

## Baseline environment

Example for a same-host reverse proxy. Provision `/var/lib/shadow-tower` first
and run this from the release directory. These are proposed production paths,
not paths the app creates or configures on the host automatically.

```sh
export SHADOW_LISTEN=127.0.0.1:8080
export SHADOW_VIEW_ONLY=1
export SHADOW_DATA_DIR=/var/lib/shadow-tower
export SHADOW_TELEMETRY=departure
export SHADOW_TAXI_DEMO=configured
export SHADOW_CIRCUIT=1
export SHADOW_LANDING=1
export SHADOW_ARRIVAL_TAXI=1
export SHADOW_BROADCAST_INTERVAL_SECONDS=3600
export SHADOW_BROADCAST_LIVE_TIMEOUT_SECONDS=900
export SHADOW_LLM_ENDPOINT=https://openrouter.ai/api/v1/chat/completions
export SHADOW_LLM_MODEL=particle-ai/particle-1
export SHADOW_LLM_MAX_TOKENS=1024
# Load SHADOW_LLM_KEY from the private service credential/environment file.
export SHADOW_DEPARTURE_STEP_SECONDS=5
export SHADOW_ASSESS_SECONDS=5
export SHADOW_RADIO_INTERVAL_SECONDS=3
export SHADOW_TTS_PROVIDER=none
export RUST_LOG=info
exec ./shadow-tower
```

Use a dedicated budget-limited OpenRouter application key in a private service
environment file. Keep management credentials on the operator's workstation.
Never place keys in the repository or a Nix derivation/store path. Leave
`SHADOW_GROUND_CONTROLLER`, `SHADOW_TOWER_CONTROLLER`,
`SHADOW_TURNAROUND_SECONDS`, `SHADOW_AERODATABOX_KEY`, OpenSky credentials and
`SHADOW_OPENAP_DATA_DIR` unset for this baseline. No speech provider is required.

Without explicit telemetry configuration the app defaults to live OpenSky.
A fresh round trip starts on first startup and saves its next scheduled slot
before model calls begin. If that attempt is interrupted before a recording
exists, restarting waits until the saved slot. With a broadcast archive, startup
resumes playback or begins a due fresh run. Viewers do not trigger flights.
The five-second simulation step produces roughly a five-minute wall-clock demo,
plus dialogue delays.

If a container or separate proxy requires a non-loopback bind, set
`SHADOW_LISTEN=0.0.0.0:8080` and `SHADOW_ALLOW_REMOTE=1`, and restrict direct
access to the application port. That flag only permits binding; it adds no auth.

## Proxy and public routes

- [ ] Terminate HTTPS and point the chosen DNS name at the deployment.
- [ ] Proxy `/events` as a long-lived SSE response: disable response buffering
      and caching, allow keepalive traffic, and set suitable idle timeouts.
- [ ] Serve/proxy `/`, `/static/*`, `/state` and `/events`.
      Permit `/audio/*` if the demo includes speech.
- [ ] Decide whether `/flights`, `/flights/{id}/events` and
      `/flights/{id}/progress` should be public. They expose stored session history.
- [ ] Block anonymous access to all `/control/*` routes and close any path
      around the proxy to the app port.
- [ ] Add connection/request limits and test several simultaneous viewers.
      Every SSE viewer receives snapshots containing geometry and flight plans;
      measure bandwidth and memory before selecting capacity.

There is no dedicated health endpoint. Use `GET /state` for an initial process
check, but distinguish a healthy paused/parked simulation from an advancing one.
A successful HTTP response alone does not prove the demo is moving.

## Persistence and operations

The configured data directory contains `flights.sqlite3`, `broadcast-bootstrap.json`
and, after a successful scheduled flight, `broadcast-session.json`, plus `session.json`,
`derived-session.json` and `audio/` when those features are used.
Preserve the bootstrap checkpoint across releases and restarts: until a completed
broadcast archive exists, it prevents an interrupted first run from causing
another immediate paid attempt. Once present, the completed archive's schedule
takes precedence.

- [ ] Put it on persistent storage outside the versioned release directory.
- [ ] Back up SQLite consistently (SQLite backup tooling, or stop the process
      before copying), together with recordings and any referenced audio.
- [ ] Define retention and disk alerts. Flight history/audio have no configured
      retention policy; the automatic demo loop grows history.
- [ ] Preserve a curated demo recording separately: Save overwrites
      `session.json`; AI replay saves `derived-session.json`.
- [ ] Verify any shipped recording fits the current replay limits: 20 MB,
      at most 3,600 frames, version 1 and airport KPDX. Include its audio files
      if audible replay is intended.
- [ ] Add service restart policy, logs and a startup check.
      SQLite history does not resume live motion. Scheduled mode can restart into the dedicated broadcast recording; other modes create a new flight.
- [ ] Keep the previous binary/assets and a database backup for rollback.
      Database migrations may prevent an older binary reading newer data;
      test rollback against a copy before replacing production files.
- [ ] Rehearse host restart and deployment replacement with persistent data.

## Public-view operating model

`SHADOW_VIEW_ONLY` accepts `1` (enabled) or `0` (disabled); other values
fail startup. When enabled, controls are absent from the HTML and blocked at the
server, including save and AI replay. Automatic turnaround uses internal state
transitions and continues normally.

The existing local operator demo can remain on its private port. The public
instance has no administrative browser login; change its environment/restart its
process to change its configuration. Do not disable public-view mode while the
instance remains exposed. Future authenticated administration is separate work.

History JSON and audio endpoints remain readable. This mode does not provide
rate limiting, TLS, data retention or user accounts; those deployment tasks
remain in the checklist. The public page describes one shared airport, and
refreshing a browser never resets it.

## Model configuration and optional audio

The model is required for the requested launch; speech is optional.

- **AI controllers:** configure `SHADOW_LLM_ENDPOINT`, `SHADOW_LLM_MODEL` and
  optionally `SHADOW_LLM_KEY`; remove the corresponding scripted-controller
  setting. Without a working policy/approval, the aircraft may hold.
- **Local speech:** install Piper and licensed voice/model configuration files;
  set the controller/pilot model paths and executable path described in README.
- **Hosted speech:** configure the `SHADOW_TTS_*` provider/model/voice/key values.
  Generated speech is stored locally and consumes provider resources.
- **Radio effects:** require FFmpeg when `SHADOW_RADIO_FX=1`.
- **OpenAP:** optional data files are needed for its separate departure mode;
  the demonstrated C12 round trip uses the scripted trajectory.

Before enabling hosted services:

- [ ] Store secrets in the host's secret mechanism or restricted environment file,
      never in the repository, static files or recordings.
- [ ] Set provider budgets and deliberate assessment/radio intervals.
      Application-level spending caps are not implemented.
- [ ] Test unavailable providers, failed readbacks and audio failures.
- [ ] Confirm browser audio works after a user gesture and transcripts remain
      usable without it.

## Release validation

Run from the repository before packaging:

```sh
cargo fmt --check
cargo test --workspace --all-targets --locked
cargo test -p shadow-sim-core --doc --locked
cargo build --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 -m unittest discover -s tests -p 'test_*.py'
node tests/map-camera.cjs
python3 tests/mock_arrival_taxi.py
python3 tests/mock_turnaround.py
python3 tests/mock_public_view.py
python3 tests/mock_broadcast.py
TEST_ARRIVAL_TAXI=1 python3 tests/mock_circuit.py
TEST_ALTERNATE_AIRPORT=1 python3 tests/mock_circuit.py
TEST_LANDING=1 python3 tests/mock_circuit.py
cargo build --release --locked
```

The integration fixtures launch `target/debug/shadow-tower`, hence the debug
build above. They use local loopback servers and scripted or mock providers;
no paid model calls are required.

On the deployed release:

- [ ] Anonymous viewing loads map/assets/transcripts; operator routes are denied.
- [ ] Two browsers observe the same flight without controlling each other.
- [ ] Watch pushback → K1 → takeoff → circuit → landing → A4 → C12.
- [ ] Verify runway occupancy persists through the exit, then clears; the aircraft
      parks at C12 at zero speed and the lower panel shows actual milestones.
- [ ] Test the chosen end-of-demo behavior and late-joining viewers.
- [ ] Test SSE reconnect, proxy idle behavior, mobile map interaction and audio.
- [ ] Exercise authorized save/replay and restart persistence on staging.
- [ ] Confirm no unintended live-data requests or paid-provider usage in baseline.

## Public release materials

- [x] Add a root MIT license file matching the code license declared in Cargo.
- [ ] Retain source provenance and visible OpenStreetMap attribution; review
      redistribution terms for bundled data and any separately shipped imagery,
      voices or OpenAP data.
- [x] Include screenshots and a complete no-API round-trip launch command in README.
- [ ] Add a short round-trip video.
- [ ] State limitations: one aircraft, simplified flight/ground motion, inferred
      graph connections, no collision handling or operational ATC validation.
- [ ] Publish the chosen release commit/tag and link the demo from the blog post.

The requested launch is a shared AI-controlled round trip with transcripts,
restricted controls and optional scheduled replay between fresh runs. Multi-aircraft traffic,
Seattle, MCP access and autonomous route planning can follow independently.

## Launch verification — 2026-11-30 Pacific / 2026-12-01 UTC

- Public URL: https://shadowtower.dev; HTTPS, static assets, history and SSE work.
- Application release: `v20261130.0.0`, source
  `ce35dade3ffe930affe3bdd09196bdbb1a55e204`.
- Pond configuration: `9db1a0802e932061f8bca06ef93da175d1952ef0`.
  The initial logging options were removed to use Pond's journald driver.
- The first Particle flight reached C12 and parked. All five accepted clearance
  stages have `controller=model` provenance. The completed flight became the
  persistent replay, with the next fresh flight scheduled on the UTC hour.
- Public control POSTs return 403, and operator controls are absent from the page.
  Browser SSE advances normally; the mobile layout fits a 390-pixel viewport.
- A deliberate service restart resumed the same recorded flight and next slot,
  without creating another flight row. The browser reconnected successfully.
- The local backup job completed. Its SQLite integrity check passed, and a copy
  restored into an isolated container replayed the completed recording without
  a provider credential or a new flight. Temporary restore artifacts were removed.
- The root-owned production credential file is mode 0600. It is separate from
  application state, images and Git. The dedicated key was validated before launch.

This verifies a service restart, not a full host reboot. Local backups are working;
offsite backup credentials remain unconfigured. Speech is disabled for this release.
The previous NixOS generation and configuration backups remain available on Pond.
