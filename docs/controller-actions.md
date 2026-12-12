# Controller action definitions

`config/controller/actions.json` is the editable action catalog. Each entry has
an engine binding (when implemented), purpose, use conditions, required inputs,
effect, constraints, optional phraseology template, and source references.
`SHADOW_ACTION_CATALOG` selects an alternative catalog file without rebuilding.
The catalog loads and validates once at the start of each mapped controller run.

The model still returns request indices. Every pending request is generated from
the current aircraft state; its permission identifies a definition in the
observation's `action_definitions` object. The catalog supplies action-specific
guidance within one controller call. It does not add a model call per action.
Blocked requests remain visible with their definitions so the model can understand
why waiting or selecting another flight is appropriate. `clearance_checks` and
the engine remain authoritative.

## Implemented bindings

| Definition | What the engine does |
| --- | --- |
| `pushback` | Starts the assigned pushback and releases the stand as movement progresses. |
| `taxi_out` | Taxis the assigned route and stops at its fixed runway hold point. |
| `takeoff` | Begins the assigned departure when runway access is permitted. |
| `hold` | Continues an **airborne** holding loop without resetting its clock. |
| `land` | Reserves required resources and begins the configured approach, after finishing a hold loop when necessary. |
| `taxi_in` | Exits the runway and taxis to the assigned destination. |

These bindings accept `flight_id`; routes, runway and movement limits are bound
by the scenario. Definitions cannot invent new parameters or remap permissions.
Whole-route reservations remain the default. With `surface.following`, taxi-out
and arrival taxi-in use rolling braking reservations; landing protects the exit
corridor upfront. The catalog describes these engine rules and cannot enable
capabilities itself. See `docs/taxi-following.md`.

## Defined but not executable yet

`follow`, `hold_position`, arbitrary `hold_short`, `continue_taxi`, and
`cross_runway` have contracts in the catalog and a `missing_capability` field.
They have no engine permission and are excluded from model action definitions.
Promoting one in configuration is rejected rather than silently enabling it.

The current `taxi_out` already stops at the fixed runway holding point. It does
not support changing that stop point or interrupting taxi movement. Rolling mode
automatically queues behind traffic without an explicit leader-selection action.
Likewise, airborne `hold` is not a way to stop a taxiing aircraft.

A deterministic single-lane taxi follower now implements retained route progress,
braking, aircraft footprint, spacing and named hold-short limits in the separate
`TaxiModel` benchmark. See `docs/taxi-following.md`. Mapped departures and
independent arrivals now share its braking solver and use section reservations
to arbitrate merges. Explicit leader selection, ground
stops and opposing-traffic resolution remain future work. The planned airport
actions remain unavailable; automatic queues do not enable those permissions.

## Procedure references and simulation assumptions

The ground-action guidance uses FAA JO 7110.65 §3-7, particularly §§3-7-1,
3-7-2 and 3-7-4, for taxi routes, following traffic, explicit runway-crossing
authorization and holding instructions:
https://www.faa.gov/air_traffic/publications/atpubs/ATC_html/chap3_section_7.html

AIM §4-3-18 describes the pilot side of taxiing and collision avoidance:
https://www.faa.gov/air_traffic/publications/atpubs/aim_html/chap4_section_3.html

These references were consulted during the December 2026 development session.
They inform the contracts; they do not certify the simulation. Whole-route
reservations, synthetic circular holds and fixed movement profiles are explicitly
simulation rules. No universal FAA following distance is asserted or configured.
Pushback responsibilities can depend on apron/nonmovement-area arrangements;
this catalog's pushback binding describes the simulator only.

Phraseology templates are illustrative reference data. They are not rendered or
transmitted by this change. An eventual renderer must obtain route and traffic
identities from validated data and handle applicable readbacks. The model's
response format remains structured request selection rather than free-form radio.

## Audit and checks

Mapped benchmark artifacts include a complete `action_catalog` snapshot, including
source URLs and planned definitions. Each controller observation records only the
definitions relevant to its pending requests and `action_catalog_version`.
This is an additive extension to `airport_graph_v4`; existing graph fields and
request indices retain their meaning. Old recorded journals still replay without
loading a catalog because action execution is unchanged.

Tests cover external guidance loading, required inputs, permission bindings,
source references, unsupported-action rejection, per-observation definitions and
full catalog audit. The existing two-arrival offline benchmark checks that the
additional guidance fits under the unchanged 64 KiB observation limit.
