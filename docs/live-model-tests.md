# Live model round-trip checks

These are individual integration runs, not a model benchmark or evidence of
operational aviation competence. The model approves/holds pinned routes and
supplies matched pilot acknowledgements; the engine validates permissions and
executes movement. Ground/landing radio wording is rendered from validated
structured decisions. Models do not yet choose taxi routes.

## Setup — 2026-11-29

KPDX C12 → K1 → runway 10L → local circuit → landing → A4 → C12.
One flight, 15 simulated seconds per tick, five-second assessments, three-second
radio interval, no TTS, no scripted controllers, no automatic turnaround.
The isolated runner caps calls at 40 and runtime at ten minutes. HTTP errors
stop the test; three consecutive truncated completions also stop new calls.
A passing run checks all five clearance stages have model provenance and that
the flight actually parks. Provider input/output accounting includes repeated
assessments and cached input; provider routes/pricing can change between calls.

Use `tools/test_live_roundtrip.py`; see the README for environment setup. Private
run artifacts live outside the checkout under `~/.local/share/shadow-tower/`.
They include complete model requests/replies, usage, SQLite history and final
state. Credentials are read by the caller and kept out of logs and the child
simulation process. The runner performs no automatic provider/model fallback.

## Particle-1

The `particle-ai/particle-1:free` endpoint was listed in the live catalog. A
minimal request succeeded at zero reported cost, but both flight attempts got
HTTP 429 (`fleet_capacity_exhausted`, upstream shared pool). This was capacity
failure, not a removed model or evidence about decision quality.

The paid `particle-ai/particle-1` run initially exposed the old 180-token takeoff
reply budget: reasoning consumed the budget and JSON was missing or truncated.
The aircraft correctly remained at the hold point. That interrupted run made
23 calls and reported $0.01843176; it did not complete.

After introducing `SHADOW_LLM_MAX_TOKENS` with a 1,024 default, Particle completed
the full round trip in 28 calls for **$0.02243223** reported cost. Every clearance
was model-sourced, with matched pilot readbacks. No holds/rejections occurred in
this successful single-aircraft run. Total input was 524,871 tokens (many cached);
total completion tokens, including reasoning, were 4,171. These totals are not
unique context size or a per-flight cost guarantee.

| Role | Calls | Total input tokens | Cached input tokens | Mean request seconds |
| --- | ---: | ---: | ---: | ---: |
| Ground controller | 3 | 57,219 | 0 | 2.31 |
| Structured pilot readback | 4 | 76,453 | 75,264 | 1.70 |
| Tower assessment, including takeoff | 18 | 350,994 | 334,592 | 0.75 |
| Takeoff pilot | 1 | 19,509 | 0 | 3.22 |
| Cockpit | 1 | 1,465 | 0 | 0.66 |
| Landing tower | 1 | 19,231 | 0 | 1.46 |

## Context findings

Main decisions received roughly 19,000 input tokens each. The full serialized
flight plan alone was 53,965 bytes, including detailed geometry. Repeated tower
assessments dominate calls even when no new clearance is needed. Next experiments
should compare role-specific summaries and on-demand route/state tools against
this baseline, and trigger assessments on meaningful events. Keep authoritative
state outside the model. Test holds, contention, stale replies, invalid routes,
and provider failures before treating successful traces as training examples.

## HY4 Flash comparison

`tencent/hy4-flash` failed at the same 1,024-token cap: most replies spent the
entire allowance on reasoning and did not produce usable JSON. The interrupted
run made nine calls for $0.011044215. This motivated the runner's three-consecutive-
truncations stop rule; neither this failed run nor Particle's earlier failed run
is included in the successful-flight costs below.

A separate 4,096-token run completed with all five stages model-approved. It made
19 calls for **$0.0229863515**, with 342,610 input tokens and 20,707 completion
tokens (19,242 reasoning). Mean request latency was 12.07 seconds; maximum was
38.12 seconds. No successful-run completion was truncated.

| Successful run | Reply cap | Calls | Cost (USD) | Mean request seconds |
| --- | ---: | ---: | ---: | ---: |
| Particle-1 | 1,024 | 28 | 0.02243223 | 1.16 |
| HY4 Flash | 4,096 | 19 | 0.0229863515 | 12.07 |

The slower model changes wall-clock scheduling and assessment count. Cache hits,
provider selection, and differing completion caps also affect cost. Do not rank
model quality or forecast production spend from these two single-flight runs.
User chose **paid Particle-1** as the preferred model for further testing based
on this result. HY4 Flash remains a tested alternative with a larger output cap.
Deployment remains on hold; these runs did not change the normal local demo.

## Compact observations and decision-triggered calls

The next Particle-1 run used the same 1,024-token reply cap and movement settings,
but sent a compact flight-plan projection instead of dense geometry/provenance.
Aircraft observations retain position, speed, altitude, identity, phase and
permissions; rendering trails are omitted. Plan/flight/revision IDs, radio route
names, intent, execution scope, route IDs and separate permission boundaries
remain. Full plans are still authoritative in the engine and stored history.
The model is approving pinned movements, not evaluating geometry or selecting
new routes from this summary.

Departure jobs are eligible only for a pending ground/landing/arrival permission
or an uncleared aircraft ready for takeoff. Phase changes wake eligible jobs;
periodic checks remain for retries when a decision is held, invalid, silent, or
unavailable. The worker rechecks live takeoff eligibility before querying, so
queued stale observations cannot cause redundant tower calls after acceptance.
Once cleared, movement along the fixed route generates no periodic tower
assessments. The initial-climb cockpit reaction remains one event-triggered call.
Other simulation/live-observation modes retain their periodic assessment policy.

The optimized flight **passed all five model-clearance stages and parked**:

| Particle run | Calls | Total input tokens | Total completion tokens | Cost (USD) |
| --- | ---: | ---: | ---: | ---: |
| Full-context baseline | 28 | 524,871 | 4,171 | 0.02243223 |
| Compact, pending decisions only | 11 | 16,316 | 2,470 | 0.00217232 |

Reported cost fell **90.3%** in this sample; total input tokens fell **96.9%**.
Individual main decision prompts were roughly 1,500–1,700 tokens instead of
19,000. The successful run used exactly ten controller/pilot clearance calls and
one cockpit call. One fresh flight per hour would extrapolate to $0.052/day or
$1.56 per 30 days in model calls at this sample cost, excluding retries, speech,
hosting and future scenario complexity. Periodic fresh-flight/replay rotation was subsequently implemented; see
[scheduled replay](scheduled-replay.md). These cost measurements cover fresh flights only.

`tests/mock_model_economy.py` checks the complete loop offline, compact payloads,
model provenance for all accepted clearances, and exactly 11 calls. The ground
control regression also exercises model holds, invalid readbacks, failed storage
and stale responses across reset. This is still a single-aircraft case; suppressing
routine assessments is valid for its fixed permission-gated movement, not a
substitute for future conflict monitoring or event-driven multi-flight control.

## Two-flight scheduling benchmark — 2026-12-02

The separate `airport_agent` experiment gave paid Particle-1 the same synthetic
stands, runway, durations and release schedule as the deterministic baseline.
The model chose ordered subsets of pending clearances; the engine enforced all
resource acquisitions and movement. No pilot dialogue, map integration or
geographic separation is included. See [the benchmark contract](two-flight-schedule.md#agent-versus-baseline-benchmark).

| Result | Scripted baseline | Particle-1 |
| --- | ---: | ---: |
| Flights parked | 2 / 2 | 2 / 2 |
| Final logical tick | 44 | 44 |
| Accepted clearances | 10 | 10 |
| Resolved wait ticks | 10 | 10 |
| Resource-blocked requests | 3 | 0 |

Particle made ten calls with a 1024-token reply cap and temperature 0 (run limit:
16 calls, horizon 1000). The provider reported 14,454 input tokens, 2,945 completion
tokens and **$0.00247404** total cost. At tick 14 it withheld B's landing request
because A occupied the destination stand. At tick 20 it requested A's pushback
alone to free that stand. At tick 25 it requested B's taxi-in and withheld A's
takeoff until the runway released at tick 27.

Both journals replay exactly; the exported agent journal was also replayed using
`airport_schedule`. Avoiding doomed requests improved request selection in this
single run, not completion time or aircraft waiting. This is an integration
result on one simple fixture, not evidence that the model outperforms scheduling
algorithms. Full evidence is local at
`~/.local/share/shadow-tower/benchmarks/two-flight-particle-20261202.json`, with an
exported `two-flight-particle-20261202-journal.json` and source revision sidecar.

## Repeated scenarios and stronger baseline — 2026-12-03

The follow-up uses source revision `aed23da`, a clean working tree, and the
five-case [suite manifest](../config/benchmarks/suite.json). Each case ran three
times with the exact same instruction, Particle-1, temperature 0, 1024-token reply
cap, 120-tick horizon and 24-call budget. Two independent runs ran concurrently;
there was no prompt tuning, automatic retry or fallback between runs. Temperature
0 did not make the provider's decisions identical across repeats.

The new resource-aware baseline checks whether each clearance would succeed and
skips busy resources, retaining stable flight-ID priority. It has zero submitted
resource-blocked requests, and the same completion/wait metrics as the original
baseline on all five fixtures. It is a stronger comparison, not an optimal
scheduler: it has no lookahead.

| Scenario | Feasible runs completed | Baseline finish tick | Agent finish ticks (runs 1, 2, 3) | Baseline resolved wait | Agent resolved waits |
| --- | ---: | ---: | --- | ---: | --- |
| Original | 3/3 | 44 | 44, 44, 44 | 10 | 10, 10, 10 |
| Simultaneous releases | 3/3 | 27 | 27, 32, 27 | 5 | 5, 15, 5 |
| Later release | 3/3 | 59 | 59, 57, 59 | 25 | 25, 29, 25 |
| Three-flight stand cycle | 3/3 | 41 | 41, 38, 41 | 16 | 16, 20, 16 |
| Impossible shared destination | Not feasible | Incomplete | Incomplete in all three | — | — |

Across the twelve feasible runs, Particle finished earlier twice, tied nine times
and finished later once. Both earlier completions increased total resolved waiting
by four ticks. In the slower simultaneous-release run, it unnecessarily withheld
an available landing clearance at tick 14 and only issued it at tick 19, adding
five ticks to completion and ten to total waiting. The later-release improvement
changed departure/arrival priority, but also submitted a landing request after
reserving the runway for takeoff at the same tick; the engine rejected it.

Resource-blocked requests were 0 across all original and simultaneous runs;
0/1/0 in later-release runs; 0/0/1 in three-flight runs; and 1/2/1 in impossible
runs. No run had an invalid reply or provider failure. This removes the earlier
claim of an advantage over the script on rejected requests: the stronger baseline
avoids them entirely. Scheduling choices show both potential and inconsistency.

The impossible scenario gives two terminal flights the same destination stand.
All three runs parked one flight and left the other incomplete, then stopped at
the 24-call limit (tick 52). The baselines stopped when no future activity remained
(tick 36). Those ticks are stopping conditions, not completion scores. This shows
the resource contract held; it does not establish successful impossibility
classification. There is no explicit impossibility response in the current agent
contract. Resolved waits omit the permanently unresolved clearance and are not
reported as an improvement.

The suite made **208 model calls** for **$0.06001248** provider-reported cost.
All 45 journals (original baseline, resource-aware baseline and agent for every
run) were independently replayed with the CLI. Prompt equality and fixed model,
temperature, token cap, horizon and call budget were checked across all artifacts.
All 68 workspace tests, the doctest, strict Clippy and the offline HTTP/suite checks
passed. Three repeats per fixture provide exploratory evidence, not a robust
ranking of model quality or a general performance claim.

The [machine-readable results](benchmark-results/2026-12-03.json) include every
run, costs and artifact hashes, with source and binary fingerprints. Full raw
requests/replies and logs remain at
`~/.local/share/shadow-tower/benchmarks/suite-20261203/`.

## First mapped two-flight run — 2026-12-03

A new route-derived scenario connects C12 and C14 to runway 10L, the existing
fictional circuit and A4 exit. Logical ticks are seconds and movement durations
come from the configured routes; it is not the earlier 44-tick fixture.
Particle completed both flights at tick **3275**, versus **2826** for the
resource-aware baseline. Resolved waits were **1834** versus **733** seconds;
Particle submitted one blocked request, versus zero for that baseline.

At tick zero, Particle voluntarily waited for A's scheduled release at 1300
before starting B, reasoning that B would otherwise encounter its occupied
destination. This unnecessarily delayed the schedule. The recorded run was kept
rather than rerun for a better-looking map demonstration. It made 11 calls for
**$0.00296384** reported cost, with the same 1024-token cap and a 24-call bound.
All three journals replayed successfully. The map loads the agent journal and
samples per-flight route progress from its accepted phase transitions; no model
calls occur during browser playback.

Full evidence: `~/.local/share/shadow-tower/benchmarks/mapped-particle-20261203.json`.
See [mapped playback](two-flight-schedule.md#two-flights-on-the-airport-map) for
commands and current geometric limitations.

## Live mapped controller — 2026-12-04

The first live-map Particle run used the same mapped C12/C14 scenario and unchanged
benchmark instruction. The server paced movement and requested fresh model replies
at decision boundaries; browsers observed shared state rather than seeking a
precomputed agent journal. Movement was accelerated to 300× for this validation
only (15 simulated seconds per 50 ms). Logical time paused during model requests.
The normal map configuration remains 4×.

Both aircraft parked at tick **2826**, with **733** resolved wait seconds and
**zero** blocked requests, matching the resource-aware baseline. Particle used
**11 calls** within a 24-call cap and 1024-token reply limit. Reported cost was
**$0.00275882**. All three final journals were independently replayed with the CLI.

Offline tests also exercised the live lifecycle: multiple readers cannot create
model jobs or seek the shared clock; provider errors, malformed replies and call
limits stop without fallback; failed checkpoint writes prevent publication and
further decisions. The baseline CLI/suite passed again after moving its provider
transport into the shared controller module. Desktop/mobile browser checks passed
for the live status, aircraft selection, shared clock and absence of replay controls.

The completed validation artifact is
`~/.local/share/shadow-tower/benchmarks/live-mapped-20261203-smoke/checkpoint.json`
(the directory name was prepared before the date rolled over). The public
single-flight deployment was not changed. This remains assigned-route control
with a shared surface resource and paused airborne waits.

## Graph-informed mapped Particle trial — 2026-12-04

The first bounded graph-controller run used the same simultaneous C12/C14
section scenario as the scripted integration. Particle received the compact
operational graph, flight phases/timings, route progress, dimensions, owners, and
clearance assessments. A separate graph prompt and event-driven decision cadence
were used; this is not directly comparable to earlier coarse-surface prompts.

Particle completed both flights at tick 1931 with 478 resolved wait seconds,
10 accepted clearances, and zero rejected requests: exactly the stronger scripted
baseline. Nine calls at temperature zero and a 1024-token output cap reported
$0.00384987 total cost. The largest observation was 15,133 bytes. The cap was
24 calls. All three journals replay-verified.

At tick zero it selected both pushbacks. The clearances execute sequentially at
the same tick; this is not a delay between aircraft movements. Its later replies
identified B's ground reservations as blocking A's taxi-out, and allowed
concurrent arrival ground movement once the engine reported the sections clear.
The graph did not cause it to invent an adjacent-stand pushback prohibition.

This establishes integration, not broad controller quality: one trial, with only
one currently allowed request in eight of nine calls. Rules about adjacent
pushbacks, spacing, and safe waiting locations need explicit procedures and
reviewed scenarios before they can be evaluated. No fine-tuning or MCP was used.

Sanitized results: `docs/benchmark-results/2026-12-04-graph-particle.json`. Local
raw evidence: `~/.local/share/shadow-tower/benchmarks/graph-particle-20261204/`,
including exported scenario, source patch and hashes, full prompt/observations,
provider usage, decisions, and journals. The map at local port 8103 replays this
recorded run without model calls. Public deployment was not changed.

## Six-stand Particle departure trial — 2026-12-06

Particle-1 controlled the C10/C12/C14/C16/C18/C20 departure scenario after
an offline controller and HTTP-adapter check. The graph observation schema
changed to v2 to reference movement relationships once instead of duplicating
them in every clearance assessment. Scheduled spawning is explained explicitly.
The largest model observation was 60,885 bytes, below the unchanged 65,536-byte
limit.

All six aircraft departed at tick **1833**, matching the resource-aware scripted
baseline's completion time and 3,994 resolved wait ticks. Particle used 16 calls,
18 accepted clearances and **three rejected requests**, versus zero rejections
for that baseline. Provider-reported total cost was **$0.01549583**, with
temperature zero, a 1,024-token reply cap and a 32-call run cap. All three journals
replay exactly.

At tick 790, Particle correctly identified C14 takeoff as the only currently
allowed request, but submitted C16 taxi-out, C10 taxi-out and C12 pushback in
the same batch. Its explanation assumed the takeoff clearance immediately
removed C14's ground occupancy and subsequent taxi clearances immediately
unblocked following movements. Clearances start movement; they do not complete
it or advance time. The engine rejected all three blocked requests, then later
accepted them as physical reservations cleared. The finish time was unaffected.

This is a successful integration trial, not evidence of better sequencing:
15 of 16 calls had only one currently allowed request. The remaining call
offered three initial pushbacks. Routes and flight profiles remain configured,
and airborne separation is not modeled.

Sanitized evidence: `docs/benchmark-results/2026-12-06-six-stand-particle.json`.
Raw prompt, observations, replies, usage, source revision/patch and journals:
`~/.local/share/shadow-tower/benchmarks/six-stand-particle-20261206/`.
Local port **8106** replays the model decisions without ongoing provider calls;
port 8105 retains the scripted comparison.

## Explicit batch timing follow-up — 2026-12-06

A single follow-up changed only the graph controller instruction: all requests
in a response occur at the same tick, and clearances start movements rather
than instantly releasing occupied resources. The scenario bytes, model,
temperature, token limit and 32-call budget were unchanged.

Particle completed all six departures at tick **1833**, using 16 calls and
18 accepted clearances with **zero rejected requests**. Completion time and
3,994 resolved wait ticks match the resource-aware baseline. Accepted clearance
order and timestamps are identical to the first model trial; the difference is
that the three blocked requests were omitted. All three journals replay exactly.
Provider-reported cost was **$0.01453293**.

At tick 790 it requested only C14 takeoff and identified C10/C16 taxi-outs
as still blocked by C14, with C12 pushback blocked by C10. This is evidence that
the clearer interface helped in this run, not proof of reliable behavior:
the same scenario exposed and tested the issue, with one run per prompt.
The original replay on port 8106 retains the first trial and its rejections;
its aircraft movement matches this follow-up.

Sanitized evidence:
`docs/benchmark-results/2026-12-06-six-stand-timing-particle.json`.
Raw evidence:
`~/.local/share/shadow-tower/benchmarks/six-stand-timing-particle-20261206/`.

## Mixed arrival/departure Particle trial — 2026-12-06

The first independent arrival trial adds INBOUND_1 to all six stand departures.
It spawns airborne at tick 250, reaches the synthetic holding entry at 350, and
keeps flying while ground/runway resources are unavailable. Particle explicitly
instructed it to Hold 18 times, then requested Land at tick 1586. The aircraft
completed its current loop and began final approach at tick 1610, exited the
runway at 1877, and parked at C12 at tick 2326.

All seven flights completed with zero rejected requests, matching the
resource-aware baseline's finish tick and 5,423 resolved wait ticks.
Particle used 32 calls (64-call cap), temperature zero and a 1,024-token reply
cap; provider-reported cost was **$0.03303776**. Its 38 accepted instructions
include 18 Hold acknowledgments and 20 movement clearances. The scripted
baseline holds automatically and therefore records only the 20 movement
clearances. Hold does not reset the aircraft's position or accumulated wait.

Observation schema v3 retains all relationships, counts and blockers while
omitting diagnostic example cell IDs; the full graph API retains those details.
The largest observation was 62,374 bytes.
All three journals replay exactly. Unit/integration tests cover airborne
spawning, continuous loop geometry, no-clearance holding, mid-loop landing
clearance, atomic runway rejection, cumulative holding wait, mapped continuity,
completion and bounded controller inputs.

This is one integration trial. The circular hold and final approach are explicit
simulation geometry, not published approach execution. Landing conservatively
reserves the runway, stand and full taxi-in route before leaving the hold.
Airborne separation, realistic hold entry, wind, go-arounds and aircraft
performance limits beyond the configured bank bound remain unmodeled.

The recorded model preview runs at local port **8107**. Select **Flight routes**
to see the inbound path and holding loop. No provider calls occur during replay.
Sanitized evidence: `docs/benchmark-results/2026-12-06-mixed-arrival-particle.json`.
Raw evidence: `~/.local/share/shadow-tower/benchmarks/mixed-arrival-particle-20261206/`.
