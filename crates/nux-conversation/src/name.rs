//! What a send, a call with an answer and a note are named by.

use nux_machine::{CallId, Cause, NoteId, RecordId, SentId};
use primer_plan::ReadId;

use crate::host::Host;

/// What the server names a send, a call or a note by, so it makes each
/// once (working choice 22): one she caused by the record that made it and
/// its id; a task's send by its cause, which every copy and the server
/// name alike; an `exposed(...)` send for a declared `assigned(...)` read by
/// the record and read, so copies and the server flushing the same exposure
/// count it once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name {
    Told(Host, SentId),
    Task(Cause),
    Call(Host, CallId),
    Note(Host, NoteId),
    Exposed(RecordId, ReadId),
}
