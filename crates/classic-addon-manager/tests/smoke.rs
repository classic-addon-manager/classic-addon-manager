//! Checks the harness itself, so CI notices when an app change breaks it: a generated world opens, its fixtures are
//! served and clicks reach the app. Tests for a task go in the gitignored `tests/local/main.rs`. See AGENTS.md.
mod harness;

use harness::{Listing, Session, World};

#[test]
fn the_harness_drives_the_app() {
    let world = World::new()
        .addon(Listing::new("Alpha").releases(&["v1.1.0", "v1.0.0"]))
        .addon(Listing::new("Beta"))
        .installed("Alpha", "v1.0.0");
    let mut session = Session::open(&world, false);
    // Alpha, one release behind, starts selected.
    assert!(session.shows("addon-Alpha"));
    assert!(session.shows("update-badge"));
    session.stage().click("sidebar-addons");
    assert!(session.shows("addon-item-Beta"));
    assert!(session.misses().is_empty(), "unanswered requests: {:?}", session.misses());
}
