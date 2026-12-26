//! One session of the Nux machine, in Rust, for any host that runs a
//! published Experience: a phone through the C library
//! (`nux-machine-capi`, which wraps this crate), and the editor's browser
//! host, which holds a session directly. It carries no compiler, no C
//! export and no `unsafe`: it runs what a server compiled, and builds for
//! any target the machine does, wasm32 among them.
//!
//! A session opens a plan's bytes as the server wrote them at publish
//! ([`Session::open`]), and plays a client host over the plan: an event the host saw is offered to `begin`, and a close, a
//! reply, a wake and a change of the client's environment are each one
//! `step` of the record. What the record knows of the world is what the
//! host says ([`world`]): whether the person is in the app, whether
//! anything else is in the way, the device's connection and her clock.
//! When the host says the person came back, the session first delivers
//! each wake the record asked for while she was away, at its own moment.
//! After each call the host reads the step's effects as flat rows by index
//! ([`Row`]).
//!
//! The session runs on a device (`nux-client-host`): its copy of the
//! record, what it has still to say to the server, and what outlives a
//! kill, kept as bytes the host writes to disk ([`Session::disk`],
//! [`Session::restore`]). The host carries the conversation's bytes
//! (`nux-conversation`): the reports it posts ([`Session::reports`]), what
//! it asks ([`Session::ask_if_current`], [`Session::call_asks`]), and the
//! server's answers, handed back in ([`Delivery::taken`],
//! [`Delivery::answer`], [`Delivery::asked`], [`Delivery::copy`]).
//!
//! Each presented native page is driven inside the engine's step
//! ([`Session::round`]): the engine's reports go in, the machine steps, and
//! its scene writes come back as the engine's operations. Each island's
//! path is held as the engine's C interface lays it out ([`engine_path`]),
//! so a host borrows it.
//!
//! See `plans/nux-one-screen-on-a-phone-plan.md`, sections 1 and 2, and
//! `plans/nux-views-slice-1-build-plan.md`, step 3.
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

pub mod adopt;
pub mod engine_path;
pub mod input;
pub mod peer;
mod rows;
pub mod scrub;
mod session;
pub mod world;

pub use adopt::{AdoptRefused, AdoptedComponentView, ElementKey, IdRemap, SlotAdoptionPolicy, adopt_component_view};
pub use input::HoveredTarget;
pub use nux_conversation::CopyHeld;
pub use nux_machine::{WebReturnMode, Write};
pub use primer_plan::ResolvedSystemBars;
pub use nux_scene_driver::{
    IslandOption, IslandState, PressTarget, SceneTarget, SwipeTarget, VIDEO_EVENT_DURATIONCHANGE, VIDEO_EVENT_ENDED, VIDEO_EVENT_PAUSE, VIDEO_EVENT_PLAYING, VIDEO_EVENT_TIMEUPDATE, VideoEvent,
};
pub use peer::{DisplayId, HingeAxis, HingeBand, PeerDisplayConfig, PeerError};
pub use rows::{Argument, ArgumentValue, Row};
pub use scrub::{
    KeyframesHoldInfo, MotionTimelineInfo, ScrubError, TimelineLoop, TimelineQuery, TimelineSource, TimelineTarget,
};
pub use session::{
    AskedAbout, CATCH_UP_LIMIT, CatchUp, ComponentArtboard, Control, Delivery, DrawnComponentValues, DrawnForRow, Due, Given, HeldDrawnField, HeldIsland, HostFault, OpenedPlan, Presentation, PresentationDurations, Reason, Refused, Reported, ReportedScriptPayload, ResourceInfo, ResourceValueKind, Restore, RowStep, Session,
    Shown, SlotValue, Status, SwipeDoes, SwipeDown, Taken, VIDEO_TIMEUPDATE_MIN_INTERVAL_MS,
};
