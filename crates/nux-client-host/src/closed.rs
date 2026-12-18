//! What the device learns, what it keeps of that while its app is closed,
//! and what its copy is given when it runs again (the build plan's 2.5).
//!
//! A closed app runs nothing. What its device learns while the app is
//! closed and it has a copy is kept twice: in what it knows, which holds
//! only the latest of each, and in order with the clock when it learned it
//! (`Alive::closed_learned`), beside what it knew before it first learned
//! anything then. The catch-up gives each replayed wake what was known at
//! its own moment from that, with the device's counts as they stood then,
//! which the host works out; the opening gives the copy the latest
//! ([`Device::news`], [`Device::opening_known`]).

use nux_machine::{KnownFact, KnownItem, Moment, news_of};
use primer_plan::Value;

use crate::device::{Device, Knows};
use crate::outbox::same_thing;

impl<K: Knows> Device<K> {
    /// It learns `item` at `now`. What it learns, and from whom, is the
    /// host's to decide. With a copy and its app closed it first keeps what
    /// it knows as it is, before it first learns anything then, and then
    /// keeps `item` with `now`, for the catch-up. With a copy and its app
    /// closed it does not learn that she is here, as a host may say: in the
    /// catch-up she is not here at any moment (the build plan's 2.5).
    pub fn learn(&mut self, item: KnownItem, now: Moment) {
        if self.closed() && matches!(&item, KnownItem::Fact { fact: KnownFact::Here, value: Value::Bool(true), .. }) {
            return;
        }
        self.keep_closed();
        self.known_mut().learns(item.clone());
        self.learned_closed(item, now);
    }

    /// It learns `item`, its own connection, as it is now. A catch-up never
    /// replays it: with a copy and its app closed what it knew before is
    /// kept, as for anything it learns then ([`Device::learn`]), but `item`
    /// is not among what it learned while closed. The copy learns the
    /// connection as it is when it next runs ([`Device::news`]).
    pub fn learns_connection(&mut self, item: KnownItem) {
        self.keep_closed();
        self.known_mut().learns(item);
    }

    /// With a copy and the app closed, before it first learns anything
    /// then, it keeps what it knows as it is (`Alive::closed_learned`).
    fn keep_closed(&mut self) {
        if self.closed() && self.alive.closed_learned.is_none() {
            self.alive.closed_learned = Some((self.known().known().clone(), Vec::new()));
        }
    }

    /// With a copy and the app closed, it has just learned `item` at `now`.
    fn learned_closed(&mut self, item: KnownItem, now: Moment) {
        if self.closed()
            && let Some((_, learned)) = self.alive.closed_learned.as_mut()
        {
            learned.push((now, item));
        }
    }

    /// What the opening gives the copy, in one `known`: what the device
    /// knows that the copy does not ([`Device::news`]), then the opening's
    /// own values, `opening`, each in place of what gives the same thing.
    pub fn opening_known(&self, opening: Vec<KnownItem>) -> Vec<KnownItem> {
        let mut items = self.news();
        for item in opening {
            keep_latest(&mut items, item);
        }
        items
    }

    /// What it knows that its copy does not: each value of its own that
    /// differs from the copy's and changed no earlier. It holds only the
    /// latest of each, so nothing it has replaced is given again, and a
    /// newer value the copy has is kept. Nothing with no copy.
    pub fn news(&self) -> Vec<KnownItem> {
        self.alive.copy.as_ref().map_or_else(Vec::new, |copy| news_of(self.known().known(), copy.known()))
    }
}

/// Put `item` among `items`, in place of one that gives the same thing
/// ([`same_thing`]).
pub fn keep_latest(items: &mut Vec<KnownItem>, item: KnownItem) {
    items.retain(|held| !same_thing(held, &item));
    items.push(item);
}
