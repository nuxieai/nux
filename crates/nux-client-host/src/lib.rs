//! One of the person's devices: the rules an app with Nuxie follows for
//! one person and one Experience, apart from the process that hosts them.
//!
//! A host hands this crate what happens on the device, one input at a
//! time, and the crate decides what the device holds and what it has to
//! say to the server. Today the host is the test harness
//! (`nux-machine-harness`), which plays the server and her devices in one
//! process; an SDK is the phone's own host. The server's half is
//! `nux-server-host`, and the words that cross between the two are
//! `nux-conversation`'s. No compiler is in it.
//!
//! The rules reach the rest of the world through three seams, and only
//! through them:
//!
//! - **The disk** ([`OnDisk`], in [`device`]): what outlives the app's
//!   process, which the host keeps where a process's death does not reach
//!   it. The rest of what the device holds is [`Alive`], which a kill
//!   loses.
//! - **What to say** ([`Outbox`], in [`outbox`]): what the device has
//!   still to say to the server, in order, each item numbered as it is
//!   said. The host says it while it has a connection.
//! - **A clock handed in**: each input carries its moment. Nothing here
//!   reads the time.
//!
//! **A kill is any death of the process, the system closing a
//! backgrounded app included, not only a person's swipe.** An app in the
//! background whose process lives on is not killed. A kill loses
//! everything in [`Alive`] and nothing on disk.
//!
//! Which rules of the build plan
//! (`plans/nux-client-and-server-experiences-build-plan.md`, section 2)
//! each file holds:
//!
//! | File | Rules |
//! | --- | --- |
//! | `device.rs` | 2.1 and 2.16: what one install holds, what outlives its process and what a kill loses, and whether its app is open |
//! | `device/disk.rs` | 2.16: what outlives the process, as the bytes a host keeps on disk |
//! | `catch_up.rs` | 2.5 and 2.8, working choices 20 and 21: when she is counted away from, what a catch-up delivers next, and the most it delivers |
//! | `closed.rs` | 2.5: what the device learns, what it keeps of that while its app is closed, and what its copy is given when it runs again |
//! | `copy.rs` | 2.5 and working choice 10: whether an offered copy is taken, whether one that arrived is kept, and the three ways a copy is let go |
//! | `heard.rs` | 2.3 and 2.5, working choice 21: what each of the server's answers does to the device, and the held answers its next start begins with |
//! | `start.rs` | 2.6: the name of the record a start on the device makes, the copy it then holds, and a start that did nothing dropped |
//! | `order.rs` | 2.3, 2.5 and 2.8: the order of a launch, a reconnect and a close, each a list of named steps a host walks |
//! | `outbox.rs` | 2.3: what a device has still to say, in order, where each thing it owes goes, the number it gives each item it says and what it forgets when the server answers, and the most it holds unsaid |
//! | `step.rs` | 2.3 and working choice 2: what a step of the copy leaves the device to say, the ending last, and said once |
//! | `tracks.rs` | the events-endpoint route, part A1: the tracks a phone queues as events of hers, read from its outbox, and the parts of each one's id |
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

pub mod catch_up;
pub mod closed;
pub mod copy;
pub mod device;
pub mod heard;
pub mod order;
pub mod outbox;
pub mod start;
pub mod step;
pub mod tracks;

/// `nux/app`'s `device`: what the person's device says of itself, as
/// the one value a record knows it by.
///
/// The resource is a shape of booleans, each a field the host says and no
/// program writes:
///
/// - [`device_resource::ON_LINE`], whether the device has a connection;
/// - [`device_resource::REDUCED_MOTION`], whether the person has asked the
///   device for less motion (Reduce Motion on iOS, Remove animations on
///   Android).
///
/// Each host that runs a record builds the value here, by the names of
/// its shape's fields ([`device_resource::value`]): a phone's session from
/// what its host said (`nux-machine-session`'s world), and the test harness
/// from what a test's steps and settings said. The library declares the same
/// names (`primer-compile`'s `library/nux/app.pr`), and a test of the
/// session holds the two to each other.
pub mod device_resource {
    use primer_plan::{Tables, TypeId, TypeKind, Value};

    /// The name of the resource.
    pub const DEVICE: &str = "device";

    /// The field that says whether the device has a connection.
    pub const ON_LINE: &str = "onLine";

    /// The field that says whether the person has asked the device for less
    /// motion (CSS's `prefers-reduced-motion`, decided 2026-12-05).
    pub const REDUCED_MOTION: &str = "prefersReducedMotion";

    /// The field that says which platform the client runs on (`"ios"`,
    /// `"android"`, or `"web"`).
    pub const PLATFORM: &str = "platform";

    /// The field that says whether the device hardware supports haptic playback.
    pub const SUPPORTS_HAPTICS: &str = "supportsHaptics";

    /// What the host has said of the device.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct DeviceSays {
        /// Whether it has a connection.
        pub online: bool,
        /// Whether the person has asked it for less motion.
        pub reduce_motion: bool,
        /// The client platform (`"ios"`, `"android"`, or `"web"`).
        pub platform: String,
        /// Whether the device hardware supports haptic playback.
        pub supports_haptics: bool,
    }

    /// `device` as a value of the shape `ty`: each field by its name
    /// ([`ON_LINE`], [`REDUCED_MOTION`], [`PLATFORM`], [`SUPPORTS_HAPTICS`]),
    /// in the shape's order. None for a type that is not a shape, or a shape
    /// with any other field or mismatched field type.
    pub fn value(t: &Tables, ty: TypeId, says: DeviceSays) -> Option<Value> {
        let fields = t.fields_of(ty)?;
        let mut values = Vec::with_capacity(fields.len());
        for field in fields {
            let name = t.string(field.name)?;
            let kind = t.type_kind(field.ty)?;
            values.push(match (name, kind) {
                (ON_LINE, TypeKind::Boolean) => Value::Bool(says.online),
                (REDUCED_MOTION, TypeKind::Boolean) => Value::Bool(says.reduce_motion),
                (PLATFORM, TypeKind::Text) => Value::Text(says.platform.clone()),
                (SUPPORTS_HAPTICS, TypeKind::Boolean) => Value::Bool(says.supports_haptics),
                _ => return None,
            });
        }
        Some(Value::Record(values))
    }

    #[cfg(test)]
    mod tests {
        #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

        use super::*;

        /// Oracle: the shape's own order of fields, by hand.
        #[test]
        fn each_field_is_filled_by_its_name_in_the_shapes_order() {
            let mut b = primer_plan::Builder::new("app", "device", 1);
            let boolean = b.ty(TypeKind::Boolean);
            let text = b.ty(TypeKind::Text);
            let all = b.shape(&[
                (REDUCED_MOTION, boolean),
                (ON_LINE, boolean),
                (PLATFORM, text),
                (SUPPORTS_HAPTICS, boolean),
            ]);
            let legacy = b.shape(&[(REDUCED_MOTION, boolean), (ON_LINE, boolean), (PLATFORM, text)]);
            let one = b.shape(&[(ON_LINE, boolean)]);
            let other = b.shape(&[(ON_LINE, boolean), ("battery", boolean)]);
            let t = b.finish();
            let says = DeviceSays {
                online: false,
                reduce_motion: true,
                platform: "ios".to_owned(),
                supports_haptics: true,
            };
            assert_eq!(
                value(&t, all, says.clone()),
                Some(Value::Record(vec![
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::Text("ios".to_owned()),
                    Value::Bool(true),
                ]))
            );
            assert_eq!(
                value(&t, legacy, says.clone()),
                Some(Value::Record(vec![
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::Text("ios".to_owned()),
                ]))
            );
            assert_eq!(value(&t, one, says.clone()), Some(Value::Record(vec![Value::Bool(false)])));
            assert_eq!(value(&t, other, says.clone()), None);
            assert_eq!(value(&t, boolean, says), None);
        }
    }
}

pub use catch_up::{CATCH_UP_LIMIT, CatchUp};
pub use closed::keep_latest;
pub use copy::{Arrival, LetGo};
pub use device::{Alive, DISK_MAGIC, DISK_VERSION, Device, DiskError, DiskPart, Knows, OnDisk};
pub use order::{CLOSE, Close, LAUNCH, Launch, RECONNECT, Reconnect};
pub use outbox::{Outbox, same_thing};
pub use start::BeforeStart;
pub use tracks::Track;
