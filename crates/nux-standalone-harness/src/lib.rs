//! Headless stand-in engine and standalone client test runner for compiled
//! Primer folders.
//!
//! Runs client/standalone `.test.pr` and `take` blocks purely on top of
//! `nux-client-host`, `nux-machine`, and the stand-in [`Engine`] with zero
//! server host dependency. Server-side test features (`call` tests, multi-device
//! `on <device>` sync, `event server`, `expect held server`, and `expect saved`)
//! are cleanly reported as requiring the Nuxie Cloud test runner.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod engine;
pub mod explore;
pub mod properties;
mod runner;

pub use engine::{Engine, Fired, Made, Node, Scene};
pub use explore::{
    DEFAULT_MAX_BRANCHES, DEFAULT_MAX_DEPTH, DEFAULT_MAX_ENUM_OUTCOMES, ExploreCategory,
    ExploreCounts, ExploreCoverageGap, ExploreFinding, ExploreFindingGroup, ExploreFindingKind,
    ExploreGroupedRepro, ExploreOptions, ExploreReport, ExploreSeverity, ExploreTrigger,
    StoryExploreReport, explore_folder, explore_folder_with_replayer, synthetic_repro_path,
};
pub use properties::{
    LiveProperty, NavigateFailed, SwipeStill, command_value_for, decode_command_value,
    decode_live_targets, is_placed_step, live_command_targets_in, live_top_properties_in,
    next_of_day, node_at, physical_path, property_for_binding_in, property_in_view,
    select_has_enabled_option_in,
};
pub use runner::{StandaloneTestRunner, test_folder, test_folder_with_properties};
