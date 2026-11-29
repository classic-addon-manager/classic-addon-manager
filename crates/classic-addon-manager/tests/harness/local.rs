//! What an agent adds for its task lives in the gitignored `tests/local/`: `fixtures.rs` with shared world builders
//! (as `harness::local::fixtures`), `scenes.rs` with `pub const SCENES: &[Scene]`, `perf.rs` with
//! `pub fn cases() -> Vec<PerfCase>`, and `main.rs`, a test target of its own for behaviour tests. build.rs sets a
//! `cam_local_*` cfg for each of the first three that exists. See AGENTS.md.
//!
//! `include!` rather than `#[path] mod`: rustfmt follows module files whatever their cfg and fails on a missing one.
use super::scenes::{PerfCase, Scene};

#[cfg(cam_local_fixtures)]
pub mod fixtures {
    include!("../local/fixtures.rs");
}

#[cfg(cam_local_scenes)]
mod local_scenes {
    include!("../local/scenes.rs");
}

#[cfg(cam_local_perf)]
mod local_perf {
    include!("../local/perf.rs");
}

pub fn scenes() -> &'static [Scene] {
    #[cfg(cam_local_scenes)]
    return local_scenes::SCENES;
    #[cfg(not(cam_local_scenes))]
    &[]
}

pub fn perf_cases() -> Vec<PerfCase> {
    #[cfg(cam_local_perf)]
    return local_perf::cases();
    #[cfg(not(cam_local_perf))]
    Vec::new()
}
