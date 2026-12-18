//! The tracks a phone queues as events of hers, read from its outbox (the
//! events-endpoint route, part A1): what the app's host hands its own
//! event queue.
//!
//! **Which.** Every item of the outbox, said and not yet answered or still
//! unsaid, that is a send this device told with no task behind it (its
//! `cause` is none) and that is `nuxie/person`'s `track`
//! (`nux_machine::tracked_name`) under a name Nuxie does not keep for
//! itself (`nux_machine::reserved`). Its properties are read only for the
//! one track a host asks for. A `goal`, an `exposed`, any other send and a track a task's
//! firing made are not listed: the server makes those, the last once by
//! the task's name, however many hosts fire it. Every item of a device's
//! outbox was told by this device, so nothing else is asked of it.
//!
//! **Read from the outbox, never from the step**, so a device restored from
//! its disk lists the same tracks with the same parts, and an item leaves
//! the list only when it leaves the outbox: when the server's answer takes
//! its number ([`crate::Outbox::answered`]), or when a copy let go drops it
//! (a track never is). The report still carries every track as before; this
//! list adds nothing to what the device says.
//!
//! **The parts of a track's id** are fixed by the step that made it and the
//! same on every restore: its send's record, generation and counter, and
//! the moment of that step, `at`; a host builds the event's id from them
//! with the event's name, its props' JSON text, the Experience and its own
//! install id. The item's number is not among them: an
//! unsaid item has none until it is said, so the same track would change
//! id as it is said. The moment is among them because the send's id alone
//! is not enough: a new copy of the record at the same generation (after a
//! kill, or a copy let go) can reuse a counter on another path, and the
//! step that does is a later one, with a later moment. The one collision
//! left is a device clock set back to the same millisecond, with the same
//! name and counter.

use nux_conversation::Said;
use nux_machine::{Moment, Sent, SentId, props_json, reserved, tracked_event, tracked_name};
use primer_plan::Tables;

use crate::outbox::Outbox;

/// One track the phone queues as an event of hers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// The event's name, as the send gives it.
    pub name: String,
    /// Its properties as the text of a JSON object, `{}` when it has none
    /// (`nux_machine::props_json`).
    pub props: String,
    /// The moment of the step that told it, on the device's clock: the
    /// moment the outbox item holds, set as it entered the outbox and never
    /// written again.
    pub at: Moment,
    /// Its send's id: the record, the generation and the counter.
    pub sent: SentId,
}

impl Outbox {
    /// The sends that are tracks this device queues, each with its name and
    /// the moment its item holds, in the order the device made them: what
    /// it said that the server's answer has not yet passed, then what it
    /// has still to say. Which sends they are is decided by the send's
    /// cause and its name alone, so counting them and finding one by its
    /// place converts no properties: reading the list one by one costs one
    /// track's properties per read, however many wait.
    fn told_tracks<'s>(&'s self, t: &'s Tables) -> impl Iterator<Item = (&'s Sent, &'s str, Moment)> {
        self.unanswered().iter().map(|(_, said)| said).chain(self.unsaid()).filter_map(move |said| {
            let Said::Send { sent, at, .. } = said else {
                return None;
            };
            if sent.cause.is_some() {
                return None;
            }
            let name = tracked_name(t, sent)?;
            (!reserved(name)).then_some((sent, name, *at))
        })
    }

    /// How many tracks this device queues as events of hers. `t` is the
    /// plan the device runs.
    pub fn track_count(&self, t: &Tables) -> usize {
        self.told_tracks(t).count()
    }

    /// Track `index` of those, oldest first; none past the last. Only this
    /// one track's properties are written as JSON.
    pub fn track(&self, t: &Tables, index: usize) -> Option<Track> {
        self.told_tracks(t).nth(index).map(|told| track_of(t, told))
    }

    /// Every track this device queues, oldest first: [`Outbox::track`] for
    /// each place.
    pub fn tracks(&self, t: &Tables) -> Vec<Track> {
        self.told_tracks(t).map(|told| track_of(t, told)).collect()
    }
}

/// The track a told send is. Its properties are what
/// `nux_machine::tracked_event` reads; a send this device's own machine
/// made always reads as its declared type, and one that somehow does not
/// is still her event, with no properties, so the count and the list never
/// disagree.
fn track_of(t: &Tables, (sent, name, at): (&Sent, &str, Moment)) -> Track {
    let props = tracked_event(t, sent).map(|event| event.props).unwrap_or_default();
    Track { name: name.to_owned(), props: props_json(&props), at, sent: sent.id }
}
