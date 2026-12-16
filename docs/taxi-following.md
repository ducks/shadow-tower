# Same-lane taxi-following foundation

`src/taxi_following.rs` is a deterministic pilot-motion model using the existing
`surface::Tracker` and `shadow_sim_core::Simulation`. It executes taxi, follow,
hold-position and continue-taxi instructions on one configured, forward-only lane.
It remains a standalone headless benchmark. The airport adapter now shares its
braking solver and supports mapped departure and arrival queues as described below.

## Motion and authority

A taxi instruction names a hold point. The aircraft's nose plus configured margin
must stop before that point. A follow instruction additionally names the immediate
aircraft ahead; self-follow, unknown leaders and skipping over another aircraft
are rejected. All aircraft respect physical traffic ahead even without an explicit
follow instruction. Passing, reversing, entering from a side branch and leaving
the lane are outside this model.

On each configured step the pilot computes a speed bounded by acceleration,
braking, the speed limit, the movement limit and the leader's previous rear
position. It does not assume the leader will move. The candidate movement plus
its remaining braking distance must fit ahead of it. A deterministic bounded
search finds a feasible speed; numerical slack used for new movement is on the
conservative side of the stopping boundary. Motion remains monotonic and cannot
jump through another aircraft.

The section tracker reserves the swept footprint through the resulting stopping
position, advances the aircraft and releases sections behind its tail. These are
rolling reservations rather than whole-route ownership. Aircraft length, wingspan,
clearance margin and section rounding are included in the constraints. The gap
must exceed two margins plus one section length in this initial adapter so that
cell rounding cannot consume the configured spacing.

Hold-position starts braking; it does not instantly set speed to zero. Continue-
taxi resumes the existing authorization and retains its hold-short limit. An
instruction to use a new hold point is rejected if it is behind the aircraft's
stopping distance. An instruction starts no movement until simulation time advances.
Invalid instructions leave the entire transition unchanged.

This model does not authorize runway entry or model a takeoff. At the final hold
point, the lead aircraft stops and the followers queue behind it.

## Configured demonstration

```sh
cargo build --release --example taxi_following
target/release/examples/taxi_following config/taxi-following-demo.json /tmp/taxi-following.json
```

The output path must be new. The JSON contains the exact configuration, scripted
instructions, every motion sample, accepted action records and a replay-verified
summary. It uses no provider, credentials or browser.

The demo starts three A320-sized aircraft on the same lane. At tick zero the lead
receives taxi to an intermediate point and the other two receive follow
instructions. All three move, then form a stopped queue. At tick 500 (125 seconds)
the lead receives an extended authorization to the runway hold point. Both
followers resume as space opens without additional commands. At tick 1100
(275 seconds), all three are stopped again:

| Aircraft | Midpoint along lane | State |
| --- | ---: | --- |
| LEAD | 629.215 m | Holding short of the 650 m marker |
| SECOND | 576.645 m | Queued behind LEAD |
| THIRD | 524.075 m | Queued behind SECOND |

The measured minimum nose-to-tail gap is 15 m (within floating-point precision).
All three moved concurrently; each reserved at most 15 five-metre sections. The
configured gap, 7 m/s speed limit, 0.5 m/s² acceleration and 1 m/s² braking are
simulation assumptions, not asserted FAA minima or calibrated aircraft performance.
The dimensions are explicitly configured as 37.57 m length and 35.8 m wingspan,
matching the A320 values already used by the mapped surface experiments.

Raw run:
`~/.local/share/shadow-tower/benchmarks/taxi-following-20261211/run.json`.
Sanitized summary:
`docs/benchmark-results/2026-12-11-taxi-following.json`.

## Mapped departure integration

`config/kpdx-following-departures.json` enables `surface.following` for the six
configured departure routes. The existing `TaxiOut` permission starts rolling
motion, with 7 m/s maximum speed, 0.5 m/s² acceleration, 1 m/s² braking and a
15 m forward buffer. These are simulation settings, not operational minima.

The airport advances motion once per simulated second. It reserves the swept
footprint through the braking distance plus buffer, checking both the previous
step's claims and reservations already committed in the current step. Shared
geometry therefore arbitrates merges without relying on another plane's predicted
movement. Ordering is deterministic: least remaining distance to the configured
holding position, then flight ID. Grid rounding and lateral footprint coverage
make the resulting spacing conservative rather than exactly 15 m nose-to-tail.

Taxi completion depends on reaching the configured endpoint at zero speed, not
on the original track's duration. The endpoint remains the existing fuselage
reference position joined to the takeoff track. It is not a newly modeled painted
hold line. The map interpolates route coordinates by actual travelled distance;
queued aircraft do not creep forward with elapsed time. Traffic telemetry includes
`taxi_motion`, actual speed and movement status; rolling taxi has no fixed duration.

Pushback retains whole-route reservations, and the departure footprint stays
reserved through takeoff completion. Takeoff still needs its own clearance. The
arrival extension is described below; return-flight scenarios remain unsupported
in rolling mode. Opposing traffic, deadlock resolution, explicit leader commands and
controller-issued ground stops remain future work. This is a conservative
section-envelope model, not rigid-body collision simulation.

Without `surface.following`, the existing movement rules and recorded journal
format remain compatible. Controller observations expose the configured following
parameters, and current taxi-out blockers use the initial braking-buffer footprint;
the full route graph still describes potential future contention.

Run the scripted map locally:

```sh
SHADOW_TELEMETRY=operations-map \
SHADOW_MAP_CONFIG=config/kpdx-following-departures.json \
SHADOW_LISTEN=127.0.0.1:8109 target/release/shadow-tower
```

## Validation

The single-lane tests check simultaneous movement, stopped queues, gap and
speed/acceleration bounds, bounded reservations, braking after a hold instruction,
resumption, atomic rejection and JSON round-trip replay. They also vary aircraft
lengths, time steps and braking rates.

The mapped six-departure resource-aware baseline finishes at tick **889**, with
up to **five aircraft in taxi-out simultaneously**. Its integration test checks
monotonic progress, speed/acceleration bounds, endpoint limits, exclusive section
claims, stopped map coordinates, exact replay after JSON serialization and
large-time-step equivalence. It also rejects future clearances without first
advancing movement. The browser test checks queue telemetry, selected aircraft,
completed departures, mobile layout and autoplay:

```sh
cargo test --bin shadow-tower following_departures_queue
node tests/mapped_taxi_following.cjs http://127.0.0.1:8109
```

The initial mapped run above is scripted. A subsequent bounded Particle trial
used the same scenario and rules: 16 calls out of a 48-call cap, 1,024 maximum
output tokens per call, and a 6,000-second horizon. All six flights departed at
tick 889 with 18 accepted clearances and zero rejected requests. The accepted
clearance timings exactly matched the resource-aware baseline. Provider-reported
cost was $0.01587771, and all three journals passed replay verification.

Up to five aircraft were in taxi-out simultaneously. Particle selected clearances;
the engine handled braking, spacing, stopped queues and automatic resumption.
This is one successful trial, not evidence of superiority or a reliability rate.
The reported 205 resolved wait ticks measure clearance waiting only and exclude
stopped time inside an already-authorized taxi movement.

Full artifact:
`~/.local/share/shadow-tower/benchmarks/taxi-following-particle-20261211/particle.json`.
Summary: `docs/benchmark-results/2026-12-11-taxi-following-particle.json`.
Recorded Particle map: `http://127.0.0.1:8110`. Playback makes no new model calls.
The public deployment is unchanged.

## Rolling arrivals

`config/kpdx-following-arrivals.json` enables the same rolling pilot for the six
independent departures and two arrivals in the existing PDX scenario. Landing
still atomically claims the runway and destination stand. With rolling mode
selected it reserves the configured runway-exit corridor plus the forward buffer,
rather than the full taxi-in route. A blocked exit rejects landing without
partially acquiring a stand, runway or ground sections. Traffic farther along the
taxi-in route can instead cause a stopped queue after landing.

`TaxiIn` starts at rest at the landing track endpoint and accelerates along the
exit and taxi-in route. The exit corridor remains reserved while exiting; the
runway releases only when actual progress reaches the existing configured exit
boundary. This retains the scenario's boundary assumption, not a new validation
of a real runway protected area. Motion continues across that boundary without
resetting speed or distance. Aircraft stop behind occupied/reserved sections and
resume automatically when space opens. Parking requires zero speed at the route
endpoint; parked aircraft retain their stand and footprint, but release unused
forward braking space. Map poses interpolate actual distance across both stages.

The section grid and aircraft envelope remain conservative. Landing has no
rollout-speed handoff to taxi: the separate taxi permission starts from rest.
Opposing routes can remain blocked indefinitely; there is no deadlock resolver or
rerouting policy. Pushback and takeoff keep their previous reservations. Return
flights remain unsupported. Live segmented execution is now available; see
`docs/live-rolling-operations.md`.
Scenarios without `surface.following` preserve their previous behavior.

Run the mixed scripted replay locally (no model calls):

```sh
SHADOW_TELEMETRY=operations-map \
SHADOW_MAP_CONFIG=config/kpdx-following-arrivals.json \
SHADOW_LISTEN=127.0.0.1:8111 target/release/shadow-tower
```

The resource-aware baseline completes six departures and parks both arrivals at
tick **1647**. This fixture does not itself produce overlapping arrival taxi;
a separate deterministic congestion test puts two arrivals behind a blocked
crossing, checks that both stop, then releases the departure occupying it and
verifies that both resume and park without another taxi clearance.

Validation covers atomic landing rejection for a blocked exit, accurate current
blocker assessments, concurrent arrival queues, runway ownership through exit,
acceleration/braking limits, monotonic map progress, stopped/parked positions,
large-step equivalence and JSON journal replay. Reproduce the focused checks:

```sh
cargo test --release --test rolling_arrivals
cargo test --release --bin shadow-tower following_arrivals_roll
node tests/mapped_rolling_arrivals.cjs http://127.0.0.1:8111
```

No new paid model trial or public deployment accompanies this extension. Controller
instructions and the action catalog now describe conditional rolling arrival
reservations; earlier recorded model results retain their original context.

Implementation checks passed: 134 release workspace tests, the simulation-core
example documentation test, strict workspace Clippy and formatting. Connected
browser checks verified arrival telemetry and selection, completed departures
and parking, mobile layout and autoplay; the desktop screenshot was inspected.
The standalone Chromium test launcher could not start in this environment
(`setsockopt: Operation not permitted`); equivalent checks used the connected
browser instead.
