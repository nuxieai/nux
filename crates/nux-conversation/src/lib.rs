//! The words of the conversation between a person's server and her
//! devices: the types both sides name, and nothing of either side's rules.
//!
//! The server's rules are in `nux-server-host` and a device's in
//! `nux-client-host`. Each depends on this crate for what crosses between
//! them, so a phone carries none of the server's code and the server none
//! of a phone's. Nothing here decides anything: each type is what one side
//! says or answers, and the rules that make and read it are the hosts'.
//!
//! What a device and the server say to each other travels as the bytes
//! `bytes.rs` writes and reads, beside the types, so the phone and the
//! server share one form.
//!
//! Which part of the build plan
//! (`plans/nux-client-and-server-experiences-build-plan.md`, section 2)
//! each file holds the words of:
//!
//! | File | Words |
//! | --- | --- |
//! | `host.rs` | 2.1 and 2.6: which device, by its number, and whose record an entry steps |
//! | `said.rs` | 2.3: what a device says, in order, the number it gives each item, and the server's answer to one item as the device gets it |
//! | `name.rs` | 2.3: what a send, a call and a note are named by, so each is made once |
//! | `answer.rs` | 2.3 and 2.5: the copy a device names when it asks before it runs anything, the copy the server gives it with the saved values beside it, what the server answers it (with the answers it holds for the plan's prepared reads), and what it answers a device that asks about a send by its name |
//! | `bytes.rs` | 2.3 and 2.5: what a device says and asks and the server answers, as bytes |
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

mod answer;
pub mod bytes;
mod host;
mod name;
mod said;

pub use answer::{Answer, Asked, CallArrival, CopyGiven, CopyHeld};
pub use host::{ClientId, Host};
pub use name::Name;
pub use said::{ItemNumber, ItemTaken, Said};
