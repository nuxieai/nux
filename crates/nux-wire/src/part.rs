//! The parts of the form another form is built from: a moment, an id, a
//! cause, a told send, a failure, a reply and a known item, each written
//! as the crate's doc gives it and read back with the caller's error.
//!
//! A record as saved writes its ids, told sends and failures with these,
//! and a form built on `nux-wire`'s parts (what a server keeps, what a
//! device and the server say to each other, what a device keeps on disk)
//! writes the same machine values with the same functions, so each has one
//! byte form wherever it is held. None of them writes a header: they are
//! parts, placed inside a form that has one.
//!
//! A reader's error `E` is the form's own: a part that does not read is a
//! [`FormError`] (cut short, a length past its bound, a flag that is
//! neither 0 nor 1, a value that does not read) or, for a number no case
//! of a table has, a [`WireError::UnknownTag`], each turned into `E`.

use nux_machine::{Cause, Failure, Id, KnownFact, KnownItem, Moment, RecordId, Reply, ResourceState, Sent};
use primer_plan::bytes::value::{self, MOST_ITEMS};
use primer_plan::bytes::{FormError, Reader, Writer};
use primer_plan::limits::{MAX_SENDS_SIZE, MAX_VALUE_SIZE};
use primer_plan::{ExternId, FactId, ResourceId, TaskId};

use crate::codes::{self, known_fact, known_item, reply, resource_state};
use crate::{Table, WireError};

/// What a form's error must be made from to read these parts.
pub trait PartError: From<FormError> + From<WireError> {}

impl<E: From<FormError> + From<WireError>> PartError for E {}

/// The bytes an id takes.
pub const ID_BYTES: usize = 8 + 4 + 8;

/// The fewest bytes a told send takes: no arguments and no cause.
pub const SENT_BYTES: usize = ID_BYTES + 4 + 4 + 1;

/// The fewest bytes a reply takes: a value with no fields.
pub const REPLY_BYTES: usize = 1 + 4;

/// The fewest bytes a known item takes: `here` as `none`, with no moment
/// it became true.
pub const KNOWN_ITEM_BYTES: usize = 1 + 1 + value::VALUE_BYTES + 8 + 1;

fn unknown<E: PartError>(table: Table, found: u8) -> E {
    E::from(WireError::UnknownTag { table, found })
}

/// A moment: whole milliseconds since the Unix epoch, signed.
pub fn write_moment<E: From<FormError>>(w: &mut Writer<E>, moment: Moment) {
    w.i64(moment.0);
}

pub fn read_moment<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Moment, E> {
    r.i64().map(Moment)
}

/// An optional moment.
pub fn write_moment_optional<E: From<FormError>>(w: &mut Writer<E>, moment: Option<Moment>) {
    if let Some(moment) = w.mark(moment) {
        write_moment(w, moment);
    }
}

pub fn read_moment_optional<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Option<Moment>, E> {
    r.optional(read_moment)
}

/// An id: the record's id, its generation, and the number from its counter.
pub fn write_id<E: From<FormError>>(w: &mut Writer<E>, id: &Id) {
    let Id {
        record,
        generation,
        counter,
    } = id;
    w.u64(record.0);
    w.u32(*generation);
    w.u64(*counter);
}

pub fn read_id<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Id, E> {
    let record = RecordId(r.u64()?);
    let generation = r.u32()?;
    let counter = r.u64()?;
    Ok(Id {
        record,
        generation,
        counter,
    })
}

/// A told send's cause: the task's row number, the moment it was armed,
/// the moment it was due, and its index among the action's told sends.
pub fn write_cause<E: From<FormError>>(w: &mut Writer<E>, cause: &Cause) {
    let Cause { task, armed, due, index } = cause;
    w.u32(task.0);
    write_moment(w, *armed);
    write_moment(w, *due);
    w.u32(*index);
}

pub fn read_cause<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Cause, E> {
    let task = TaskId(r.u32()?);
    let armed = read_moment(r)?;
    let due = read_moment(r)?;
    let index = r.u32()?;
    Ok(Cause { task, armed, due, index })
}

/// A told send: its id, its declaration, its arguments, and its cause.
pub fn write_sent<E: From<FormError>>(w: &mut Writer<E>, sent: &Sent) -> Result<(), E> {
    let Sent { id, send, fields, cause } = sent;
    write_id(w, id);
    w.u32(send.0);
    value::write_list(w, "send arguments", fields, MAX_SENDS_SIZE)?;
    if let Some(cause) = w.mark(cause.as_ref()) {
        write_cause(w, cause);
    }
    Ok(())
}

pub fn read_sent<E: From<FormError>>(r: &mut Reader<'_, E>) -> Result<Sent, E> {
    let id = read_id(r)?;
    let send = ExternId(r.u32()?);
    let fields = value::read_list(r, "send arguments", MAX_SENDS_SIZE)?;
    let cause = r.optional(read_cause)?;
    Ok(Sent { id, send, fields, cause })
}

/// A failure: its code's number, then its reason and its message as texts.
pub fn write_failure<E: From<FormError>>(w: &mut Writer<E>, failure: &Failure) -> Result<(), E> {
    let Failure { code, reason, message } = failure;
    w.u8(codes::failure_code(*code));
    w.text("failure reason", reason, MAX_VALUE_SIZE)?;
    w.text("failure message", message, MAX_VALUE_SIZE)
}

pub fn read_failure<E: PartError>(r: &mut Reader<'_, E>) -> Result<Failure, E> {
    let found = r.u8()?;
    let code = codes::failure_code_of(found).ok_or_else(|| unknown::<E>(Table::FailureCode, found))?;
    let reason = r.text("failure reason", MAX_VALUE_SIZE)?;
    let message = r.text("failure message", MAX_VALUE_SIZE)?;
    Ok(Failure { code, reason, message })
}

/// A reply: its number, then its answer's fields or its failure.
pub fn write_reply<E: From<FormError>>(w: &mut Writer<E>, case: &Reply) -> Result<(), E> {
    match case {
        Reply::Value(fields) => {
            w.u8(reply::VALUE);
            value::write_list(w, "reply fields", fields, MOST_ITEMS)
        }
        Reply::Failure(failure) => {
            w.u8(reply::FAILURE);
            write_failure(w, failure)
        }
    }
}

pub fn read_reply<E: PartError>(r: &mut Reader<'_, E>) -> Result<Reply, E> {
    match r.u8()? {
        reply::VALUE => Ok(Reply::Value(value::read_list(r, "reply fields", MOST_ITEMS)?)),
        reply::FAILURE => Ok(Reply::Failure(read_failure(r)?)),
        found => Err(unknown::<E>(Table::Reply, found)),
    }
}

/// A resource's state: its number, then a ready state's value.
pub(crate) fn write_resource_state<E: From<FormError>>(w: &mut Writer<E>, state: &ResourceState) -> Result<(), E> {
    w.u8(codes::resource_state(state));
    match state {
        ResourceState::Loading | ResourceState::Failed | ResourceState::Open => Ok(()),
        ResourceState::Ready(ready) => value::write(w, ready),
    }
}

pub(crate) fn read_resource_state<E: PartError>(r: &mut Reader<'_, E>) -> Result<ResourceState, E> {
    Ok(match r.u8()? {
        resource_state::LOADING => ResourceState::Loading,
        resource_state::READY => ResourceState::Ready(value::read(r)?),
        resource_state::FAILED => ResourceState::Failed,
        resource_state::OPEN => ResourceState::Open,
        found => return Err(unknown::<E>(Table::ResourceState, found)),
    })
}

/// A known item: its number, then a resource's row number, its state and
/// the moment it changed; or which fact, its value, the moment it changed
/// and the moment it became true, optional.
pub fn write_known_item<E: From<FormError>>(w: &mut Writer<E>, item: &KnownItem) -> Result<(), E> {
    match item {
        KnownItem::Resource { resource, state, changed } => {
            w.u8(known_item::RESOURCE);
            w.u32(resource.0);
            write_resource_state(w, state)?;
            write_moment(w, *changed);
        }
        KnownItem::Fact {
            fact,
            value,
            changed,
            became_true,
        } => {
            w.u8(known_item::FACT);
            match fact {
                KnownFact::Here => w.u8(known_fact::HERE),
                KnownFact::Clear => w.u8(known_fact::CLEAR),
                KnownFact::Fact(row) => {
                    w.u8(known_fact::FACT);
                    w.u32(row.0);
                }
            }
            value::write(w, value)?;
            write_moment(w, *changed);
            write_moment_optional(w, *became_true);
        }
    }
    Ok(())
}

pub fn read_known_item<E: PartError>(r: &mut Reader<'_, E>) -> Result<KnownItem, E> {
    match r.u8()? {
        known_item::RESOURCE => {
            let resource = ResourceId(r.u32()?);
            let state = read_resource_state(r)?;
            let changed = read_moment(r)?;
            Ok(KnownItem::Resource { resource, state, changed })
        }
        known_item::FACT => {
            let fact = match r.u8()? {
                known_fact::HERE => KnownFact::Here,
                known_fact::CLEAR => KnownFact::Clear,
                known_fact::FACT => KnownFact::Fact(FactId(r.u32()?)),
                found => return Err(unknown::<E>(Table::KnownFact, found)),
            };
            let value = value::read(r)?;
            let changed = read_moment(r)?;
            let became_true = read_moment_optional(r)?;
            Ok(KnownItem::Fact {
                fact,
                value,
                changed,
                became_true,
            })
        }
        found => Err(unknown::<E>(Table::KnownItem, found)),
    }
}

#[cfg(test)]
mod tests {
    use nux_machine::{FailureCode, Moment};
    use primer_plan::Value;

    use super::*;

    fn bytes(write: impl FnOnce(&mut Writer<WireError>) -> Result<(), WireError>) -> usize {
        let mut w = Writer::new();
        assert_eq!(write(&mut w), Ok(()));
        w.finish().len()
    }

    /// The fewest bytes of each part are what its emptiest form writes, so
    /// a length checked against them never refuses a real list.
    #[test]
    fn the_fewest_bytes_are_the_emptiest_forms() {
        let id = Id {
            record: RecordId(0),
            generation: 0,
            counter: 0,
        };
        assert_eq!(
            bytes(|w| {
                write_id(w, &id);
                Ok(())
            }),
            ID_BYTES
        );
        let sent = Sent {
            id,
            send: ExternId(0),
            fields: Vec::new(),
            cause: None,
        };
        assert_eq!(bytes(|w| write_sent(w, &sent)), SENT_BYTES);
        assert_eq!(bytes(|w| write_reply(w, &Reply::Value(Vec::new()))), REPLY_BYTES);
        let failure = Reply::Failure(Failure {
            code: FailureCode::Offline,
            reason: String::new(),
            message: String::new(),
        });
        assert!(bytes(|w| write_reply(w, &failure)) >= REPLY_BYTES);
        let here = KnownItem::Fact {
            fact: KnownFact::Here,
            value: Value::None,
            changed: Moment(0),
            became_true: None,
        };
        assert_eq!(bytes(|w| write_known_item(w, &here)), KNOWN_ITEM_BYTES);
        let loading = KnownItem::Resource {
            resource: ResourceId(0),
            state: ResourceState::Loading,
            changed: Moment(0),
        };
        assert!(bytes(|w| write_known_item(w, &loading)) >= KNOWN_ITEM_BYTES);
    }

    /// A told send's arguments are bounded by `MAX_SENDS_SIZE`, the bound
    /// the machine holds all told sends' arguments inside (the crate's
    /// table of bounds), not by a value's size rule: the most writes and
    /// reads back, and one more is refused by the writer and by the reader.
    #[test]
    fn a_told_sends_arguments_are_bounded_by_the_sends_size() {
        let id = Id {
            record: RecordId(1),
            generation: 2,
            counter: 3,
        };
        let told = |count: u32| Sent {
            id,
            send: ExternId(4),
            fields: vec![Value::None; count as usize],
            cause: None,
        };
        let too_long = WireError::TooLong {
            field: "send arguments",
            length: u64::from(MAX_SENDS_SIZE) + 1,
            most: MAX_SENDS_SIZE,
        };

        // Past a value's size rule, and at the bound: written and read back.
        assert!(MAX_SENDS_SIZE > MAX_VALUE_SIZE);
        let most = told(MAX_SENDS_SIZE);
        let mut w = Writer::<WireError>::new();
        assert_eq!(write_sent(&mut w, &most), Ok(()));
        let written = w.finish();
        let mut r = Reader::<WireError>::new(&written);
        assert_eq!(read_sent(&mut r), Ok(most));
        assert_eq!(r.finish(), Ok(()));

        // One more: the writer refuses it.
        let mut w = Writer::<WireError>::new();
        assert_eq!(write_sent(&mut w, &told(MAX_SENDS_SIZE + 1)), Err(too_long.clone()));

        // Bytes claiming one more: the reader refuses them before reading any.
        let mut claimed = Writer::<WireError>::new();
        write_id(&mut claimed, &id);
        claimed.u32(4);
        claimed.u32(MAX_SENDS_SIZE + 1);
        let claimed = claimed.finish();
        assert_eq!(read_sent(&mut Reader::<WireError>::new(&claimed)), Err(too_long));
    }
}
