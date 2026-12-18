//! What a device asks with, and what the server answers it.

use nux_machine::{CallId, GivenValue, Held, Moment, Record, RecordId, Reply};
use primer_plan::{EntryId, ExternId, Value};

/// The copy a device holds, as it names it when it asks whether that copy
/// is current: all the server reads of it (`Server::answer`, in
/// `nux-server-host`), the record's id, its generation and its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyHeld {
    pub id: RecordId,
    pub generation: u32,
    pub entry: Option<EntryId>,
}

impl CopyHeld {
    /// How a device names `copy` when it asks.
    pub fn of(copy: &Record) -> CopyHeld {
        CopyHeld {
            id: copy.id(),
            generation: copy.generation(),
            entry: copy.entry(),
        }
    }
}

/// The copy the server gives a device (`Server::copy`, in
/// `nux-server-host`): its record, and beside it the values the device is
/// given to lay on it in the copy's first step, its `arrive`. While a
/// Client Experience is open on the record, `given` holds each value the
/// author marked `persist` as the server last heard it, with the moment it
/// changed; otherwise it is empty, since the record holds them as they
/// stand.
#[derive(Clone, Debug, PartialEq)]
pub struct CopyGiven {
    pub record: Record,
    pub given: Vec<GivenValue>,
}

/// What the server answers a client that asks before it runs anything
/// (working choice 21).
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Whether the client's copy is the server's record at its generation,
    /// not ended.
    pub current: bool,
    /// When the server last heard from her.
    pub heard: Option<Moment>,
    /// Whether the server believes an app of hers open on another device.
    pub elsewhere: bool,
    /// The latest record she has, as the server holds it: its record once
    /// an entry has started it, none before. The device keeps the latest it
    /// hears of (`Device::hears_of`, in `nux-client-host`), so a start it
    /// makes names the record after it.
    pub has: Option<RecordId>,
    /// The answers the server holds for the plan's prepared reads, from
    /// what Nuxie knows of her (`facts::held`, in `nux-server-host`): the
    /// same answers its own starts begin with. The client's next start
    /// begins with them, so a read they answer is not asked. None when the
    /// server holds none.
    pub held: Held,
}

/// The server's answer to a phone that asks about a send by its name
/// (`Outcomes::asked`, in `nux-server-host`).
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    /// It settled: the kept reply.
    Reply(Reply),
    /// It is still out: the phone waits for its reply.
    Wait,
    /// It never arrived, or a phone asked before it did: the name is
    /// refused, and the answer is `offline`.
    Offline,
}

/// A send with an answer a device made at the server, arriving there
/// (`Server::send_arrives`, in `nux-server-host`): the call's id, the
/// Experience plan's extern it calls, and its arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct CallArrival {
    pub call: CallId,
    pub send: ExternId,
    pub arguments: Vec<Value>,
}
