//! A start on the device (the build plan's 2.6): the name of the record it
//! makes, the copy it then holds, and a start that did nothing dropped as if
//! it had not happened.

use nux_conversation::Said;
use nux_machine::{Ending, Environment, Record, RecordId, View};

use crate::device::Device;

/// The record `said` names: a start's, an opening's, a save's, a note's,
/// a send's and an ending's own; none for the app's word or a next time.
fn named(said: &Said) -> Option<RecordId> {
    match said {
        Said::Start { id, .. } | Said::Opened { id, .. } | Said::Saved { id, .. } | Said::Send { id, .. } => Some(*id),
        Said::Note { id, .. } => Some(id.record),
        Said::Ending(record) => Some(record.id()),
        Said::Word { .. } | Said::Told(_) => None,
    }
}

/// What the device held that a start replaces ([`Device::before_start`]),
/// held again when the start did nothing ([`Device::drop_unstarted`]): its
/// copy, the view that goes with it, and the copy the server last gave it.
#[derive(Clone, Debug, PartialEq)]
pub struct BeforeStart {
    copy: Option<Record>,
    view: View,
    told: Option<(RecordId, u32)>,
}

impl<K> Device<K> {
    /// The name of the record a start on the device makes: the next after
    /// the latest record it knows of, or `first`, the name the host gives
    /// when it knows of none. It knows the latest record the server told it
    /// of when it last heard from it (`OnDisk::heard_of`), its own copy
    /// once an entry has started it, the record it last ended, and each
    /// record named by what it has not yet said or has said and the server
    /// has not yet taken (a kill throws its copy away but keeps those);
    /// never the server's record as it stands since. So two starts made
    /// with no connection in a row are two records, whose sends and notes
    /// have different names, a start made after a kill does not take the
    /// name of a record the server has not yet heard end, and two devices
    /// that start the same entry offline, each knowing the same latest
    /// record, give the same name: by the build plan's 2.6 they started the
    /// same Client Experience, and the name is how the server tells.
    pub fn start_id(&self, first: RecordId) -> RecordId {
        let outbox = &self.disk.outbox;
        let owed = outbox.unsaid.iter().chain(outbox.unanswered().iter().map(|(_, said)| said)).map(named);
        let known = self
            .disk
            .heard_of
            .into_iter()
            .chain(self.alive.copy.iter().filter(|copy| copy.entry().is_some()).map(Record::id))
            .chain(self.disk.ended.map(|(id, _)| id))
            .chain(self.disk.call_arrivals.iter().map(|arrival| arrival.call.record))
            .chain(owed.flatten());
        match known.max_by_key(|id| id.0) {
            Some(latest) => RecordId(latest.0.saturating_add(1)),
            None => first,
        }
    }

    /// What it holds that a start replaces, kept so that a start that did
    /// nothing can give it back ([`Device::drop_unstarted`]).
    pub fn before_start(&self) -> BeforeStart {
        BeforeStart {
            copy: self.alive.copy.clone(),
            view: self.alive.view.clone(),
            told: self.disk.told,
        }
    }

    /// A start on the device made `record` (`begin`, in `nux-machine`): it
    /// holds it as its copy, with a fresh view seeded with the host's
    /// `environment`. One that `joined` the server's record is a copy the
    /// server gave it (`OnDisk::told`); one it made itself is no copy the
    /// server gave.
    pub fn start(&mut self, record: Record, joined: bool, environment: Environment) {
        self.disk.told = joined.then(|| (record.id(), record.generation()));
        self.alive.copy = Some(record);
        self.alive.view = View {
            environment,
            shared_surface: self.alive.view.shared_surface,
            ..View::default()
        };
    }

    /// After a start's step: a copy the step ended `unstarted` did nothing,
    /// so the start did not happen. The device holds again what it held
    /// before the start (`before`), says nothing of it, neither the start
    /// nor an ending, and does not mark the record as one it ended, so the
    /// same trigger starts or joins again and names its record as it did.
    /// The name of the start dropped comes back; nothing, and nothing
    /// changes, when its copy did not end `unstarted`.
    pub fn drop_unstarted(&mut self, before: BeforeStart) -> Option<RecordId> {
        let id = self.alive.copy.as_ref().filter(|copy| copy.ended() == Some(Ending::Unstarted)).map(Record::id)?;
        self.alive.copy = before.copy;
        self.alive.view = before.view;
        self.disk.told = before.told;
        Some(id)
    }
}
