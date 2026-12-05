# Agent guide

## Dev harness

Runs the app's real window on data you generate. Code in `crates/classic-addon-manager/tests/`, test builds only.

There are no ready-made fixtures or scenes. To see or test a screen, first write a scene (see Local work) with the
data it needs, then render it.

| Command | Does |
|---|---|
| `just shot [FILTER]` | Renders scenes to `target/harness/<renderer>/shots/<scene>/actual.png` |
| `just shot-baseline` / `just shot-diff` | Saves renders as a baseline / compares against it, writes `diff.png` |
| `just test-ui [FILTER]` | Behaviour tests |
| `just perf-baseline` / `just perf` | Saves frame times and heap / fails when a case is 15% slower or holds 15% more heap |
| `just linux <recipe>` | Runs a recipe in the Linux container |

Filters match part of a scene or case name. A filter with no match lists them all.

### Local work

The harness ships no fixtures, scenes or tests. Write what your task needs in the gitignored
`crates/classic-addon-manager/tests/local/`, never in tracked files. All four files are optional:

- `fixtures.rs`: shared world builders, reachable as `crate::harness::local::fixtures`
- `scenes.rs`: `pub const SCENES: &[Scene]`, picked up by `shot*` and `perf`
- `perf.rs`: `pub fn cases() -> Vec<PerfCase>`, picked up by `perf`
- `main.rs`: `#[test]`s, run by `test-ui`

```rust
// scenes.rs
use classic_addon_manager::PageId;
use crate::harness::{Listing, Reply, World, scenes::Scene};

pub const SCENES: &[Scene] = &[
    Scene {
        name: "outdated",
        about: "One addon a release behind",
        world: || World::new()
            .addon(Listing::new("Accountant").author("Gaijin").releases(&["v2.3.1", "v2.3.0"]))
            .installed("Accountant", "v2.3.0"),
        act: |_| {},
    },
    Scene {
        name: "catalog-down",
        about: "Catalog request fails",
        world: || World::new().reply("GET", "/addons", Reply::error(500, "down")),
        act: |s| s.navigate(PageId::Addons),
    },
];

// main.rs
#[path = "../harness/mod.rs"]
mod harness;
use harness::{Listing, Session, World};

#[test]
fn up_to_date_addon_has_no_update() {
    let world = World::new().addon(Listing::new("Stonks")).installed("Stonks", "v1.0.0");
    let mut session = Session::open(&world, false);
    assert!(!session.shows("update-badge"));
}
```

### Notes

- `World` and `Listing` builders are in `tests/harness/world.rs`, stage actions in `tests/harness/scenes.rs`.
- `World::reply` replaces or adds any server answer. Requests nothing answers are listed in `unanswered_requests`.
- Elements are found by id only when their builder calls `.test_support()` after `.id(...)`.
- `report.json` also flags `settled: false` (still animating).
- `CAM_DIRTY_FRAMES=1 just shot-diff` draws and captures only what changed, as the app does, instead of the whole
  window: a cached view that misses an update shows in the diff.
- A `PerfCase` with `refresh: false` times frames that redraw only what its `before_frame` changed (hover, typing).
- `perf` reports `heap_kib` (what the open case holds on the Rust heap) and `allocs_per_frame`.
- The clock is frozen at 2026-06-15 12:00 UTC. Read time through `cam_core::clock`, never `Utc::now()` or `Local`.
- Baselines are per machine and stay in `target/`.
- App log: `target/harness/<renderer>/app.log`.
