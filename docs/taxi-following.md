# Same-lane taxi-following foundation

`src/taxi_following.rs` is a deterministic pilot-motion model using the existing
`surface::Tracker` and `shadow_sim_core::Simulation`. It executes taxi, follow,
hold-position and continue-taxi instructions on one configured, forward-only lane.
It is a headless movement benchmark, not yet the airport's `AirportModel` or map.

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

## Validation and next integration

Tests check simultaneous movement, both stopped queues, gap and speed/acceleration
bounds at every sample, bounded forward reservations, braking distance after a
hold instruction, resumption with the original movement limit, atomic rejection,
and exact replay after JSON serialization. Larger time advances match individual
steps. Additional cases vary aircraft lengths, step intervals and braking rates.

The existing airport adapter advances taxi phases by elapsed time along fixed
tracks. Connecting this pilot model will require progress-driven phase completion
and map sampling, followed by merge and opposing-traffic tests for the six stand
routes. Along-route spacing on one lane is not sufficient to establish swept-wing
clearance through a bend or intersection.

The airport controller catalog therefore still marks the corresponding ground
actions as unavailable to `AirportModel`. Its missing-capability notes now point
to integration and remaining geometry controls. No existing recorded map run or
public demo was changed by this foundation.
