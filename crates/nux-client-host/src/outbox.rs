//! What a device has still to say to the server, and the number it gives
//! each item it says (the build plan's 2.3).
//!
//! A device says, in order: the start it took, `opened`, what it saved, its
//! notes, its told sends, its word on itself, the next times it worked out,
//! and last its ending, which a later step replaces or takes back
//! ([`crate::Device::after_step`]). It says them at once while it has a
//! connection; with none they wait here, kept in order so cross-device
//! state replays losslessly when the connection returns.
//!
//! Each item takes the next number as it is said ([`Outbox::number`]), and
//! is kept until the server's answer passes that number
//! ([`Outbox::answered`]). The host applies what the device heard first,
//! as it hears it, before anything that follows from the answer, and
//! nothing that follows undoes it, a refusal included.

use std::collections::VecDeque;

use nux_conversation::{ItemNumber, ItemTaken, Said};
use nux_machine::{KnownItem, Moment};

/// What a device has still to say to the server, in order, and what it
/// said that the server's answer has not yet passed, each with the number
/// it gave it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outbox {
    /// What it has still to say, in order. Read through
    /// [`Outbox::unsaid`]; written by what it owes ([`Outbox::owe`],
    /// [`Outbox::owe_closed`]), by the device's rules in this crate, and as
    /// the host says the next item ([`Outbox::next_to_say`]).
    pub(crate) unsaid: VecDeque<Said>,
    /// The last number it gave an item it said ([`ItemNumber`]): each item
    /// it says takes the next one, in the order it says them. Written only
    /// by [`Outbox::number`].
    numbered: ItemNumber,
    /// Each item it said that the server's answer has not yet passed, with
    /// its number: kept until an answer says the server has taken that
    /// number or a later one. Written only by [`Outbox::number`] and
    /// [`Outbox::answered`].
    unanswered: Vec<(ItemNumber, Said)>,
}

impl Outbox {
    /// An outbox as a host kept it ([`crate::OnDisk::load`]): what it has
    /// still to say, the last number it gave, and what it said that the
    /// server's answer has not yet passed. The caller has checked the
    /// numbering ([`Outbox::numbering_holds`]).
    pub(crate) fn kept(unsaid: VecDeque<Said>, numbered: ItemNumber, unanswered: Vec<(ItemNumber, Said)>) -> Outbox {
        Outbox { unsaid, numbered, unanswered }
    }

    /// Whether numbers kept as unanswered are ones this outbox could have
    /// left: [`Outbox::number`] gives each item the number after the last,
    /// and [`Outbox::answered`] forgets only the oldest, so what is left is
    /// none, or a run that starts at one or more, goes up by one from each
    /// item to the next (staying at `u64::MAX` once there, as
    /// [`ItemNumber::next`] does), and ends at the last number it gave.
    pub(crate) fn numbering_holds(numbered: ItemNumber, unanswered: &[(ItemNumber, Said)]) -> bool {
        let (Some((first, _)), Some((last, _))) = (unanswered.first(), unanswered.last()) else {
            return true;
        };
        *first > ItemNumber(0)
            && *last == numbered
            && unanswered.windows(2).all(|pair| pair[1].0 == pair[0].0.next())
    }

    /// What it has still to say, in order.
    pub fn unsaid(&self) -> &VecDeque<Said> {
        &self.unsaid
    }

    /// The next thing it has to say, taken off what it has still to say:
    /// the host says it now ([`Outbox::number`]). None when it has nothing
    /// left to say.
    pub fn next_to_say(&mut self) -> Option<Said> {
        self.unsaid.pop_front()
    }

    /// The last number it gave an item it said: none said is zero.
    pub fn numbered(&self) -> ItemNumber {
        self.numbered
    }

    /// What it said that the server's answer has not yet passed, each with
    /// its number, in the order it said them.
    pub fn unanswered(&self) -> &[(ItemNumber, Said)] {
        &self.unanswered
    }

    /// It owes the server `said`, in the order it happened (the build
    /// plan's 2.3): ahead of an unsaid ending, which a later step replaces
    /// or takes back ([`crate::Device::after_step`]), or, `first`, ahead of
    /// everything, as the app's word as it reaches the server. Only the
    /// latest word counts, and only the latest next time of a resource:
    /// either replaces an unsaid one in place, a word keeping what the
    /// earlier one said that it does not, except when it closed: a word
    /// that it is open again drops that.
    pub fn owe(&mut self, said: Said, first: bool) {
        let replaces = |held: &Said| match (held, &said) {
            (Said::Word { .. }, Said::Word { .. }) => true,
            (Said::Told(held), Said::Told(item)) => same_thing(held, item),
            _ => false,
        };
        if let Some(held) = self.unsaid.iter_mut().find(|held| replaces(held)) {
            match (held, said) {
                (Said::Word { open, here, clear, closed }, Said::Word { open: now_open, here: now_here, clear: now_clear, closed: now_closed }) => {
                    *closed = if now_open == Some(true) { None } else { now_closed.or(*closed) };
                    *open = now_open.or(*open);
                    *here = now_here.or(*here);
                    *clear = now_clear.or(*clear);
                }
                (held, said) => *held = said,
            }
            return;
        }
        if first {
            self.unsaid.push_front(said);
        } else if matches!(self.unsaid.back(), Some(Said::Ending(_))) {
            self.unsaid.insert(self.unsaid.len().saturating_sub(1), said);
        } else {
            self.unsaid.push_back(said);
        }
    }

    /// The app's word that it is closed, and when, `at`: owed after
    /// everything it owes already, an unsaid ending included, in front of
    /// nothing, since it is the last thing that happened while the app was
    /// open (the build plan's 2.3). An unsaid word takes it in place, as any
    /// later word does ([`Outbox::owe`]).
    ///
    /// A killed app says the last moment it noted itself open (the build
    /// plan's 2.8). How often an app notes it is the SDK's; the moment is
    /// handed in.
    pub fn owe_closed(&mut self, at: Moment) {
        let word = Said::Word { open: Some(false), here: Some(false), clear: None, closed: Some(at) };
        if self.unsaid.iter().any(|held| matches!(held, Said::Word { .. })) {
            self.owe(word, false);
        } else {
            self.unsaid.push_back(word);
        }
    }

    /// It says `said` to the server: the item takes the next number, in the
    /// order it is said, and is kept until the server's answer passes that
    /// number ([`Outbox::answered`]). An item said again, such as its last
    /// ending, is said anew and takes a new number.
    pub fn number(&mut self, said: &Said) -> ItemNumber {
        self.numbered = self.numbered.next();
        self.unanswered.push((self.numbered, said.clone()));
        self.numbered
    }

    /// The server answered that the last number it took from this device
    /// is `answer.taken`: every item numbered at or below it is forgotten.
    pub fn answered(&mut self, answer: ItemTaken) {
        self.unanswered.retain(|(number, _)| *number > answer.taken);
    }
}

/// Whether two items give the same resource or fact.
pub fn same_thing(a: &KnownItem, b: &KnownItem) -> bool {
    match (a, b) {
        (KnownItem::Resource { resource: a, .. }, KnownItem::Resource { resource: b, .. }) => a == b,
        (KnownItem::Fact { fact: a, .. }, KnownItem::Fact { fact: b, .. }) => a == b,
        _ => false,
    }
}
