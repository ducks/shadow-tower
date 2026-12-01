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
