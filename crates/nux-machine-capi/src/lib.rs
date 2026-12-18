//! One session of the Nux machine behind a small C interface, for a host
//! that draws on a phone. It carries no compiler: it runs what a server
//! compiled.
//!
//! The session itself is `nux-machine-session`, in Rust; this crate wraps
//! it for C. A host opens a plan's bytes and its views' bytes, as the
//! server wrote them at publish (`nux_machine_session_open`), says what the
//! record knows of the world (whether the person is in the app, whether
//! anything else is in the way, the device's connection and her clock),
//! delivers what it saw, and reads each step's effects as flat rows by
//! index.
//!
//! A session hands the host, for each presented native page, a driver for
//! the engine's player ([`driver`]): inside the engine's step the player
//! hands the driver its reports (a tap among them), the machine steps, and
//! its scene writes go straight back through the engine's writer. Its other
//! effects are rows the host reads after the step.
//!
//! The C interface is `include/nux_machine.h`, written by hand. [`ffi`] is
//! its implementation and [`driver`] holds the driver's mirrors of the
//! engine's types and the callbacks the engine calls; these two are the
//! only modules with `unsafe`. Compiling `.pr` source into a session is
//! for tests only, and lives beside this crate in `nux-machine-capi-compile`.
//!
//! See `plans/nux-one-screen-on-a-phone-plan.md`, sections 1 and 2, and
//! `plans/nux-views-slice-1-build-plan.md`, step 3.
#![deny(unsafe_code)]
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

pub mod driver;
pub mod ffi;

pub use driver::{NuxMachinePlayerDriver, NuxMachineSceneCommandObject, NuxMachineSceneCommandOutcome, NuxMachineSceneWriterCalls};
pub use ffi::*;
