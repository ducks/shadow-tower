# shadow-sim-core

A small synchronous simulation core with no aviation, web, database, or AI dependencies. This is an experimental local crate, not yet published to crates.io.

Implement `Model` with your state, actions, events, and validation errors. Its transition function receives immutable state and a logical tick, and returns replacement state plus ordered events. The core rejects backward time, numbers accepted transitions, and verifies accepted-action replay. `Resources` supplies exclusive ownership; `Scheduler` orders actions by tick and insertion order.

```rust
use shadow_sim_core::{Model, Simulation};

struct Counter;
impl Model for Counter {
    type State = u64;
    type Action = u64;
    type Event = u64;
    type Error = &'static str;
    fn transition(state: &u64, _: u64, increment: &u64)
        -> Result<(u64, Vec<u64>), Self::Error>
    {
        let next = state.checked_add(*increment).ok_or("overflow")?;
        Ok((next, vec![next]))
    }
}
let initial = Simulation::new(0);
let (next, record) = initial.propose::<Counter>(10, 3).unwrap();
// Persist `record` here, then replace the current simulation with `next`.
assert_eq!(*next.state(), 3);
assert_eq!(initial.replay::<Counter>(&record).unwrap(), next);
```

Run a complete non-aviation example:

```sh
cargo run -p shadow-sim-core --example workshop
```

For integration contracts, persistence, and current limits, see the repository's [integration guide](../../docs/simulation-core.md).
