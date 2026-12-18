//! What a device says to the server, item by item, and the number it gives
//! each.

use nux_machine::{KnownItem, Moment, NoteId, NoteKind, Record, RecordId, Sent};
use primer_plan::{EntryId, SlotId, Value};

/// The number an install gives each item it says, counting up from one,
/// its own count apart from every other install's (the build plan's 2.3).
/// The server keeps the last number it took from each install
/// (`InstallRow::taken`) and takes only an item numbered after it; zero
/// is the number of an install it has taken nothing from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemNumber(pub u64);

impl ItemNumber {
    /// The number after this one: what an install gives the next item it
    /// says. At `u64::MAX` it stays there, and the server takes nothing more
    /// from that install.
    pub fn next(self) -> ItemNumber {
        ItemNumber(self.0.saturating_add(1))
    }
}

/// The server's answer to one item a device said, as the device gets it:
/// the last number the server has taken from that install, so the device
/// may forget every item numbered at or below it. Nothing else of what the
/// server made of the item reaches the device; the server's own host
/// follows that up (`ItemAnswer`, in `nux-server-host`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemTaken {
    /// The last number the server has taken from the install, this item's
    /// when it took it.
    pub taken: ItemNumber,
}

/// What a client has still to say to the server, in the order it said it
/// (working choice 2, the build plan's 2.3): its start, `opened`, what it
/// saved, its notes, its told sends, its word on itself, the next times it
/// worked out, and last its ending, which a later step replaces or takes
/// back.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// The app's word on itself (the build plan's 2.8): whether it is open,
    /// whether she is here, and whether nothing else is showing on it, and,
    /// on a word that it is closed, `closed`, when it closed, by the
    /// device's clock. Only the latest counts: a later word replaces an
    /// unsaid one in place (`Outbox::owe`, in `nux-client-host`).
    Word { open: Option<bool>, here: Option<bool>, clear: Option<bool>, closed: Option<Moment> },
    /// A next time a schedule reads, worked out on the device
    /// (`Kind::NextTime`): a later one of the same resource replaces an
    /// unsaid one in place.
    Told(KnownItem),
    /// A start this client's copy took, forwarded to the server
    /// (`Record::forwarded`), and whether the copy had not made its
    /// `started` note when it said it (`unsaid`, a start at rest whose
    /// first task's action has not run).
    Start { entry: EntryId, fields: Vec<Value>, unsaid: bool, at: Moment, id: RecordId },
    /// The client opened its copy of this record at this generation.
    Opened { id: RecordId, generation: u32 },
    /// A step of its copy, of this record, generation and entry, saved these
    /// slots at `at`, the step's moment by the device's clock: the moment
    /// the values changed on the phone.
    Saved { id: RecordId, generation: u32, entry: Option<EntryId>, slots: Vec<(SlotId, Value)>, at: Moment },
    /// A step of its copy made this note.
    Note { entry: EntryId, kind: NoteKind, id: NoteId, at: Moment },
    /// A step of its copy, of this record and entry, told this send, at this
    /// generation, at `at` by the device's clock: the moment a `track` it
    /// is counts from.
    Send { id: RecordId, generation: u32, entry: Option<EntryId>, sent: Sent, at: Moment },
    /// Its copy ended its Client Experience: this is the copy.
    Ending(Record),
}
