//! Away from when, and the order of a catch-up (the build plan's 2.5,
//! working choices 20 and 21).
//!
//! A closed app's wakes are not lost: when it next runs its copy, as the
//! app opens or as it gets a connection, it first delivers each wake the
//! copy asked for while it was closed, at its own moment, in time order,
//! with her still away. This file says what comes next and how many; the
//! host runs the loop, with its clock: it moves the clock to each moment,
//! gives the copy in one `known` what was known by then, rebuilt from what
//! the device kept while closed ([`Device::begin_catch_up`]) with its
//! counts as they stood then, and what it works out for that moment, and
//! steps the wake when the copy still asks for it. Nothing the catch-up leaves
//! the device to say is said until it is done.

use nux_conversation::Answer;
use nux_machine::{Known, KnownItem, Moment, Record};

use crate::device::Device;

/// The most wakes one catch-up delivers. It is the spec's number
/// (`specs/experience-language-redesign.md`, section 16, "A closed app"):
/// "When the app opens, the client first delivers each wake the record
/// asked for while it was closed, at its own moment, in time order, with
/// her still away and with what was known by then, each `next HH:MM`
/// worked out for that moment; it stops after 1000." After it the catch-up
/// stops quietly, and what is still due is judged at the opening, or when
/// the app next opens.
pub const CATCH_UP_LIMIT: usize = 1_000;

/// What a catch-up delivers next ([`Device::catch_up_next`]), and at which
/// moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatchUp {
    /// The moment she counts as away from (`since`, [`Device::away_from`]),
    /// where that is later than the app's close: what was known then is
    /// given to the copy at that moment, whether or not it asked to be woken
    /// then. Nothing is woken for it.
    Learned(Moment),
    /// The copy's wake, at its own moment: what was known by then is given
    /// first, and the wake goes if the copy still asks for it after that.
    Wake(Moment),
}

impl CatchUp {
    /// The moment it is delivered at.
    pub fn at(self) -> Moment {
        match self {
            CatchUp::Learned(at) | CatchUp::Wake(at) => at,
        }
    }
}

impl<K> Device<K> {
    /// When she has been away from, as this device counts it at `now`, the
    /// model's `since` in `catchUp` (working choice 21, the build plan's 2.5
    /// and 2.8): without a connection (no `answer`), its own closing moment;
    /// with one, `now` while the server believes an app of hers open on
    /// another device, and otherwise the later of its own close and the
    /// moment the server last heard from her.
    pub fn away_from(&self, answer: Option<Answer>, now: Moment) -> Option<Moment> {
        match answer {
            None => self.disk.closed_at,
            Some(answer) if answer.elsewhere => Some(now),
            Some(answer) => answer.heard.max(self.disk.closed_at),
        }
    }

    /// A catch-up begins: it takes what was learned while the app was
    /// closed (`Alive::closed_learned`), which only a catch-up reads, and
    /// hands it back for the host to read what was known at each moment.
    /// The opening's own `known` gives the latest ([`Device::news`]).
    pub fn begin_catch_up(&mut self) -> Option<(Known, Vec<(Moment, KnownItem)>)> {
        self.alive.closed_learned.take()
    }

    /// What a catch-up to `target` delivers next, of the device's own: none
    /// once nothing is due at or before `target`. `since`, the moment she
    /// counts as away from when that is later than the app's close, first
    /// at its own moment, so that a wake at the same moment reads it; then
    /// the copy's next wake. The host keeps `since` until it is delivered,
    /// and weaves in what is its own between these.
    pub fn catch_up_next(&self, target: Moment, since: Option<Moment>) -> Option<CatchUp> {
        let wake = self.alive.copy.as_ref().and_then(Record::wake).filter(|at| *at <= target);
        match (since.filter(|at| *at <= target), wake) {
            (Some(since), wake) if wake.is_none_or(|wake| since <= wake) => Some(CatchUp::Learned(since)),
            (_, wake) => wake.map(CatchUp::Wake),
        }
    }
}
