//! What one install holds, split by whether it outlives the process.
//!
//! A kill is any death of the app's process: a person swiping the app
//! away, and the system closing an app in the background, alike. An app
//! sent to the background whose process lives on is not killed, and keeps
//! everything. What a kill leaves is [`OnDisk`]; what it loses is
//! [`Alive`]. A [`Device`] holds both, and a host keeps the first where a
//! process's death does not reach it, as the bytes `disk.rs` writes
//! ([`OnDisk::encode`], [`OnDisk::load`]).

use nux_conversation::CallArrival;
use nux_machine::{CallId, Counts, Held, Known, KnownItem, Marks, Moment, Record, RecordId, Saved, View};

use crate::outbox::Outbox;

mod disk;

pub use disk::{DISK_MAGIC, DISK_VERSION, DiskError, DiskPart};

/// What one install holds: what outlives its process ([`OnDisk`]) and
/// what a kill loses ([`Alive`]).
///
/// `K` is how the host holds what the device knows: plain [`Known`] for a
/// phone's host, and a type of the test harness's own that guards who
/// writes it. Whatever it is, it is reached only through
/// [`Device::known`] and [`Device::known_mut`], as the task marks are
/// through [`Device::marks`] and [`Device::marks_mut`], and the rules that
/// read or write it ask only that it [`Knows`].
#[derive(Clone, Debug, PartialEq)]
pub struct Device<K = Known> {
    /// What outlives the process.
    pub disk: OnDisk<K>,
    /// What a kill loses.
    pub alive: Alive,
}

/// What outlives the app's process (the build plan's 2.16 and Levi's
/// item 27 of 2026-11-28): what the device has still to say, with its
/// numbering, its counts and task marks, what it knows, and what it last
/// heard from the server and last did.
#[derive(Clone, Debug, PartialEq)]
pub struct OnDisk<K = Known> {
    /// What it has still to say, and what it said that the server has not
    /// yet answered, each with its number ([`Outbox`]). Saves, notes, told
    /// sends and an ending already here at a kill were true when they were
    /// queued, and are still said after it.
    pub outbox: Outbox,
    /// Its counts of each entry.
    pub counts: Counts,
    /// Its own task marks, for the tasks it judges at rest: kept beside
    /// the counts, never sent, and not replaced when it takes the server's
    /// counts. A new device's are all false.
    ///
    /// On disk across a kill: decided by Levi on 2026-11-28 (J). Reached
    /// only through [`Device::marks`] and [`Device::marks_mut`].
    marks: Marks,
    /// What it knows. On disk across a kill, so that with no connection it
    /// answers with what it last learned: decided by Levi on 2026-11-28
    /// (I). Reached only through [`Device::known`] and
    /// [`Device::known_mut`].
    known: K,
    /// When its app last closed.
    pub closed_at: Option<Moment>,
    /// The record and generation of the Client Experience it last ended.
    pub ended: Option<(RecordId, u32)>,
    /// The record and generation the server last gave it.
    pub told: Option<(RecordId, u32)>,
    /// The latest record the server has told it the person has: it is told
    /// whether she has one each time it hears from the server (the build
    /// plan's 2.3).
    pub heard_of: Option<RecordId>,
    /// The record the server last gave it, as saved, with the values
    /// marked `persist` as they have changed on the device since (Levi's
    /// item 27 of 2026-11-28): what an Experience already going opens from
    /// after a kill with no connection. Nothing fills it yet; a later part
    /// of job F does.
    pub given: Option<Saved>,
    /// Sends with an answer into a mutation that this device made at the
    /// server and has not yet seen settle, oldest first: kept across a kill
    /// so the next launch can still post their arrival (`encode_call_arrival`)
    /// instead of asking by name before the server has seen them.
    pub call_arrivals: Vec<CallArrival>,
}

/// What a kill loses: whether its app is open, the running copy, with its
/// unmarked state, its page stack and its timers, the view that goes with
/// it, the sends with an answer that are out, what was learned while the
/// app was closed, and the held answers it last heard from the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Alive {
    /// Whether its app is open. Read only through [`Device::is_open`], and
    /// written only by the device's inputs ([`Device::opens`],
    /// [`Device::closes`], [`Device::set_open`]). A kill loses it with the process: the next
    /// launch is an opening.
    pub(crate) open: bool,
    /// Its copy of the record, while an Experience is open on it as a
    /// Client Experience.
    pub copy: Option<Record>,
    /// The view each step of the copy returns, handed to the next.
    pub view: View,
    /// The sends with an answer it sent the server, by id, oldest first:
    /// it asks about each by its name while its copy has it out. One made
    /// with no connection is answered `offline` at once and never sent.
    pub sent: Vec<CallId>,
    /// Live on-demand `source server` read calls awaiting replies (`UNIV-7193`),
    /// kept in memory only (never persisted across a kill) and pruned as soon
    /// as `copy.reads()` drops an old `out`.
    pub read_arrivals: Vec<CallArrival>,
    /// While it has a copy and its app is closed: what it knew before it
    /// first learned anything then, and each item it has learned since,
    /// with the clock when it learned it, in order. What it knows keeps
    /// only the latest of each, and a replayed wake is given what it knew
    /// at its own moment. After a kill no copy is left to catch up.
    pub closed_learned: Option<(Known, Vec<(Moment, KnownItem)>)>,
    /// The held answers of the last answer the server gave it
    /// (`Answer::held`), which each start it makes from here begins with.
    /// Read only through [`Device::held`] and written only by
    /// [`Device::answer`], which replaces them whole: an answer with none
    /// leaves none. Kept in memory only, so a kill loses them, and a launch
    /// holds none until it has asked and heard again.
    pub(crate) held: Held,
}

/// How a host holds what the device knows (the `K` of [`Device`]): read
/// whole, and written only by learning one item at a time. Plain [`Known`]
/// is one; the test harness has its own.
pub trait Knows {
    /// What it knows.
    fn known(&self) -> &Known;

    /// It learns `item` (`Known::learn`, in `nux-machine`).
    fn learns(&mut self, item: KnownItem);
}

impl Knows for Known {
    fn known(&self) -> &Known {
        self
    }

    fn learns(&mut self, item: KnownItem) {
        self.learn(item);
    }
}

impl<K> OnDisk<K> {
    /// What it knows.
    pub fn known(&self) -> &K {
        &self.known
    }

    /// Its own task marks.
    pub fn marks(&self) -> &Marks {
        &self.marks
    }
}

impl<K> Device<K> {
    /// A device that knows `known` and holds `counts` and `marks`, with
    /// nothing to say, no copy, nothing heard from the server, and its app
    /// not open.
    pub fn new(known: K, counts: Counts, marks: Marks) -> Device<K> {
        Device {
            disk: OnDisk {
                outbox: Outbox::default(),
                counts,
                marks,
                known,
                closed_at: None,
                ended: None,
                told: None,
                heard_of: None,
                given: None,
                call_arrivals: Vec::new(),
            },
            alive: Alive::default(),
        }
    }

    /// What it knows.
    pub fn known(&self) -> &K {
        &self.disk.known
    }

    /// What it knows, to write.
    pub fn known_mut(&mut self) -> &mut K {
        &mut self.disk.known
    }

    /// Its own task marks.
    pub fn marks(&self) -> &Marks {
        &self.disk.marks
    }

    /// Its own task marks, to write.
    pub fn marks_mut(&mut self) -> &mut Marks {
        &mut self.disk.marks
    }

    /// Whether its app is open: the one function that says it.
    pub fn is_open(&self) -> bool {
        self.alive.open
    }

    /// Whether it has a copy and its app is not open: it runs nothing, and
    /// what it learns is kept for the catch-up as the app next opens or as
    /// it next gets a connection ([`Device::learn`]).
    pub fn closed(&self) -> bool {
        self.alive.copy.is_some() && !self.alive.open
    }

    /// Whether its copy has started and not ended.
    pub fn running(&self) -> bool {
        self.alive.copy.as_ref().is_some_and(|copy| copy.entry().is_some() && copy.ended().is_none())
    }

    /// How many things the device still has to say: every item queued in the
    /// outbox plus every exposure held on its copy (or on its saved `given`
    /// record when no copy is alive) waiting for its `assigned(...)` answer.
    pub fn unsaid_count(&self) -> usize {
        let held = self.alive.copy.as_ref().map_or_else(
            || self.disk.given.as_ref().map_or(0, |saved| saved.held_exposures.len()),
            |copy| copy.held_exposures().len(),
        );
        self.disk.outbox.unsaid().len().saturating_add(held)
    }

    /// The app opens: from here on its copy runs as an open app's. What an
    /// opening asks, catches up on, says and learns is the launch's, in its
    /// order; this is the moment in it at which the app is open.
    pub fn opens(&mut self) {
        self.alive.open = true;
    }

    /// The app closes at `at`: it is no longer open, and it remembers when
    /// it closed (`OnDisk::closed_at`), which it says when it next reaches
    /// the server (the build plan's 2.8). It does not owe the word that it
    /// is closed here: the device first learns its own close and its copy
    /// steps it, and only then is the word owed
    /// ([`crate::Outbox::owe_closed`]), after what that step left it to
    /// say, as the last thing that happened while the app was open.
    pub fn closes(&mut self, at: Moment) {
        self.alive.open = false;
        self.disk.closed_at = Some(at);
    }

    /// Whether the app is open, for setting a device up before anything
    /// happens on it: nothing is said or learned of it. A host restoring
    /// itself sets it so, and a test setting its scene. It is never for an
    /// opening or a close while the device runs: an app that opens is
    /// [`Device::opens`], with the launch around it, and one that closes is
    /// [`Device::closes`].
    pub fn set_open(&mut self, open: bool) {
        self.alive.open = open;
    }
}
