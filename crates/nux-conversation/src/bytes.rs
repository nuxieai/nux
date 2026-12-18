//! What a device and the server say to each other, as bytes: what a device
//! says ([`Said`]), one item it reports with its number, what it asks with
//! (the copy it holds, [`CopyHeld`], and a call's id), and the server's
//! answers it reads ([`ItemTaken`], [`Answer`], [`Asked`], a copy given,
//! [`CopyGiven`]).
//! A phone and the server both write and read them with these functions,
//! so the two sides agree by sharing one form, and neither needs the
//! other's rules.
//!
//! # The header
//!
//! Everything encoded starts with the same 7 bytes:
//!
//! | bytes | what                                                                     |
//! | ----- | ------------------------------------------------------------------------ |
//! | 4     | the magic, `N` `U` `X` `C` (`4e 55 58 43`)                               |
//! | 1     | the kind: what follows (table below)                                     |
//! | 2     | the version of this form, [`CONVERSATION_VERSION`], a little-endian `u16` |
//!
//! | kind | what follows                                  | functions                                          |
//! | ---- | --------------------------------------------- | -------------------------------------------------- |
//! | 1    | what a device says, alone                     | [`encode_said`], [`decode_said`]                     |
//! | 2    | one item a device reports                     | [`encode_report`], [`decode_report`]                 |
//! | 3    | the last number the server took               | [`encode_taken`], [`decode_taken`]                   |
//! | 4    | the answer to a device that asks              | [`encode_answer`], [`decode_answer`]                 |
//! | 5    | the answer about a send by name               | [`encode_asked`], [`decode_asked`]                   |
//! | 6    | a device asks whether its copy is current     | [`encode_ask_if_current`], [`decode_ask_if_current`] |
//! | 7    | a device asks about a send by name            | [`encode_ask_about_call`], [`decode_ask_about_call`] |
//! | 8    | the copy the server gives a device that takes | [`encode_copy`], [`decode_copy`]                     |
//! | 9    | a send with an answer arriving at the server  | [`encode_call_arrival`], [`decode_call_arrival`]     |
//!
//! A reader checks the magic, then the version, then the kind, and reads no
//! further when one is not what it expects: other magic is
//! [`BytesError::NotConversation`], another version
//! [`BytesError::UnknownVersion`], another kind [`BytesError::WrongKind`].
//! One version covers all nine kinds, and moves whenever the bytes of any
//! existing kind change. Adding kind 9 kept version 5 because no existing
//! kind's bytes changed and every reader built before it refuses kind 9 as
//! [`BytesError::WrongKind`] before reading the body. Nothing may follow the
//! last field.
//!
//! # The fields
//!
//! The parts (whole numbers, a yes or no, an optional, a list, a moment, a
//! value) are written as `nux-wire` writes them, and so are the machine's
//! values this form carries: an id, a told send, a known item and a reply
//! are `nux-wire`'s parts ([`nux_wire::part`]), and a record is nested as
//! `nux-wire`'s record as saved: a `u32` length, then
//! `nux_wire::encode_saved`'s bytes of it saved. An optional yes or no is an optional whose
//! inside is a yes or no.
//!
//! | kind   | fields                                                                       |
//! | ------ | ---------------------------------------------------------------------------- |
//! | said   | what is said (below)                                                         |
//! | report | its number, a `u64`; then what is said (below)                               |
//! | taken  | `taken`, a `u64`                                                             |
//! | answer | `current`, a yes or no; `heard`, an optional moment; `elsewhere`, a yes or no; `has`, an optional record id, a `u64`; `held`, a list of: the read's row number, a `u32`, then its value |
//! | asked  | `1` then a reply; `2` for wait; `3` for offline                              |
//! | ask if current | the copy held, an optional of: the record's id, a `u64`; its generation, a `u32`; the entry's row number, optional, a `u32` |
//! | ask about a call | the call's id                                                      |
//! | copy   | the copy given, an optional of: the record, nested; then `given`, a list of: the slot's row number, a `u32`; its value; `changed`, a moment |
//! | call arrival | the Experience plan's name, a `u64`; the call's id; the extern's row number, a `u32`; its arguments, a list of values |
//!
//! **What is said** is its number, then what its case carries:
//!
//! | number | said   | then                                                                                       |
//! | ------ | ------ | ------------------------------------------------------------------------------------------ |
//! | 1      | word   | `open`, `here`, `clear`, each an optional yes or no; `closed`, an optional moment           |
//! | 2      | told   | a known item                                                                               |
//! | 3      | start  | the entry's row number, a `u32`; its fields, a list of values; `unsaid`, a yes or no; `at`, a moment; the record's id, a `u64` |
//! | 4      | opened | the record's id, a `u64`; its generation, a `u32`                                           |
//! | 5      | saved  | the record's id, a `u64`; its generation, a `u32`; the entry's row number, optional, a `u32`; its slots, a list of: the slot's row number, a `u32`, then its value; `at`, a moment |
//! | 6      | note   | the entry's row number, a `u32`; its kind (`1` started, `2` shown, `3` ended), a `u8`; its id; `at`, a moment |
//! | 7      | send   | the record's id, a `u64`; its generation, a `u32`; the entry's row number, optional, a `u32`; the told send; `at`, a moment |
//! | 8      | ending | the copy, a record, nested                                                                 |
//!
//! A number no case of this form's tables has is refused
//! ([`BytesError::UnknownTag`]), and one of a part `nux-wire` reads is too
//! ([`BytesError::Part`]).
//!
//! # What decoding promises
//!
//! Only well-formed bytes, a record (an ending's copy, a copy given) that
//! loads against the plan it is read with (`Record::load`), and a call
//! arriving whose plan name matches `plan`, whose extern is a server-placed
//! send with an answer in `plan`, and whose arguments fit that extern's
//! parameters: anything else is [`BytesError::Load`]. Whether the rest names
//! rows of that plan, and whether the host believes it, stay with the host
//! that reads it. A list of this form's own has no bound but the bytes: its
//! length is checked against the bytes left before anything is made for it.
//! A part `nux-wire` reads keeps that form's bounds, and a call arrival's
//! arguments keep `MAX_VALUE_SIZE`. Decoding never panics. A writer refuses
//! what a reader would, a record that does not load against the plan and a
//! call arrival that does not fit the plan included, so whatever encodes
//! decodes.

use core::fmt;

use nux_machine::{CallId, Fault, FaultCode, GivenValue, Held, HeldAnswer, NoteKind, Record, RecordId};
use primer_plan::bytes::{FormError, value};
use primer_plan::limits::MAX_VALUE_SIZE;
use primer_plan::{AnsweredBy, EntryId, ExternId, Place, Plan, PlanName, ReadId, RowId, SlotId, Value};
use nux_wire::WireError;
use nux_wire::part::{
    read_id, read_known_item, read_moment, read_moment_optional, read_reply, read_sent, write_id, write_known_item,
    write_moment, write_moment_optional, write_reply, write_sent,
};

use crate::answer::{Answer, Asked, CallArrival, CopyGiven, CopyHeld};
use crate::said::{ItemNumber, ItemTaken, Said};

/// The version of this form every encoding carries in its header. It moves
/// whenever the bytes of any kind change: 4 holds an enum's value as its
/// word; 5 gives a copy the saved values beside its record.
pub const CONVERSATION_VERSION: u16 = 5;

/// The first four bytes of everything encoded.
pub const MAGIC: [u8; 4] = *b"PRMC";

/// The header's length: the magic, the kind and the version.
pub const HEADER_LEN: usize = 7;

type Reader<'a> = primer_plan::bytes::Reader<'a, BytesError>;
type Writer = primer_plan::bytes::Writer<BytesError>;

/// The bound on a list of this form's own: none but the bytes.
const UNCAPPED: u32 = u32::MAX;

/// The fewest bytes a saved slot takes: its row number and a value's tag.
const SLOT_BYTES: usize = 4 + value::VALUE_BYTES;

/// The fewest bytes a held answer takes: its read's row number and a
/// value's tag.
const HELD_BYTES: usize = 4 + value::VALUE_BYTES;

/// The fewest bytes a value given beside a copy takes: its slot's row
/// number, a value's tag and a moment.
const GIVEN_BYTES: usize = 4 + value::VALUE_BYTES + 8;

/// What an encoding holds, named by the header's kind byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Said,
    Report,
    Taken,
    Answer,
    Asked,
    AskIfCurrent,
    AskAboutCall,
    Copy,
    CallArrival,
}

impl Kind {
    /// Its byte in the header.
    pub fn byte(self) -> u8 {
        match self {
            Kind::Said => 1,
            Kind::Report => 2,
            Kind::Taken => 3,
            Kind::Answer => 4,
            Kind::Asked => 5,
            Kind::AskIfCurrent => 6,
            Kind::AskAboutCall => 7,
            Kind::Copy => 8,
            Kind::CallArrival => 9,
        }
    }
}

/// Which of this form's tables a number that names no case was read
/// against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Said,
    NoteKind,
    Asked,
}

/// Why bytes did not decode, or a value did not encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BytesError {
    /// The bytes do not start with [`MAGIC`].
    NotConversation,
    /// The header names a version this reader does not read.
    UnknownVersion { found: u16, known: u16 },
    /// The header names another kind than the one asked for.
    WrongKind { found: u8, expected: Kind },
    /// A number no case of `table` has.
    UnknownTag { table: Table, found: u8 },
    /// A part `nux-wire` reads in place (a known item, an id, a told send,
    /// a reply) named a number no case of its table has.
    Part(WireError),
    /// A record (an ending's copy, a copy given) did not write or read as
    /// `nux-wire`'s record.
    Record(WireError),
    /// A record (an ending's copy, a copy given) did not load against the
    /// plan (`Record::load`).
    Load(Fault),
    /// A part of the form did not read or write: cut short, bytes left
    /// over, a length past its bound, a value too deep, a yes or no that is
    /// neither, a text that is not UTF-8, a number that is not finite.
    Form(FormError),
}

impl fmt::Display for BytesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BytesError::NotConversation => write!(f, "not what a device and the server say: the magic is not PRMC"),
            BytesError::UnknownVersion { found, known } => write!(f, "version {found}; this reader reads {known}"),
            BytesError::WrongKind { found, expected } => {
                write!(f, "kind {found} where {expected:?} (kind {}) was asked for", expected.byte())
            }
            BytesError::UnknownTag { table, found } => write!(f, "{table:?}: no case numbered {found}"),
            BytesError::Part(error) => write!(f, "{error}"),
            BytesError::Record(error) => write!(f, "the record: {error}"),
            BytesError::Load(fault) => write!(f, "the record does not load: {fault:?}"),
            BytesError::Form(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for BytesError {}

impl From<FormError> for BytesError {
    fn from(error: FormError) -> BytesError {
        BytesError::Form(error)
    }
}

impl From<WireError> for BytesError {
    fn from(error: WireError) -> BytesError {
        BytesError::Part(error)
    }
}

/// What a device says, alone, as bytes. It refuses what a reader would: a
/// value past the form's bounds, or an ending's copy that does not load
/// against `plan`.
pub fn encode_said(plan: &Plan, said: &Said) -> Result<Vec<u8>, BytesError> {
    encode(Kind::Said, |w| write_said(w, plan, said))
}

/// What a device says, alone, from bytes. An ending's copy is loaded
/// against `plan`, the plan of the record it is a copy of.
pub fn decode_said(plan: &Plan, bytes: &[u8]) -> Result<Said, BytesError> {
    decode(bytes, Kind::Said, |r| read_said(r, plan))
}

/// One item a device reports, with the number it gave it, as bytes. It
/// refuses what [`encode_said`] refuses.
pub fn encode_report(plan: &Plan, number: ItemNumber, said: &Said) -> Result<Vec<u8>, BytesError> {
    encode(Kind::Report, |w| {
        w.u64(number.0);
        write_said(w, plan, said)
    })
}

/// One item a device reports, with its number, from bytes, read as
/// [`decode_said`] reads what is said.
pub fn decode_report(plan: &Plan, bytes: &[u8]) -> Result<(ItemNumber, Said), BytesError> {
    decode(bytes, Kind::Report, |r| {
        let number = ItemNumber(r.u64()?);
        Ok((number, read_said(r, plan)?))
    })
}

/// The last number the server has taken from an install, as bytes.
pub fn encode_taken(taken: &ItemTaken) -> Vec<u8> {
    let ItemTaken { taken } = taken;
    let mut w = writer(Kind::Taken);
    w.u64(taken.0);
    w.finish()
}

/// The last number the server has taken from an install, from bytes.
pub fn decode_taken(bytes: &[u8]) -> Result<ItemTaken, BytesError> {
    decode(bytes, Kind::Taken, |r| Ok(ItemTaken { taken: ItemNumber(r.u64()?) }))
}

/// The server's answer to a device that asks before it runs anything, as
/// bytes. It refuses a held value past the form's bounds, as a reader
/// would.
pub fn encode_answer(answer: &Answer) -> Result<Vec<u8>, BytesError> {
    let Answer { current, heard, elsewhere, has, held } = answer;
    encode(Kind::Answer, |w| {
        w.flag(*current);
        write_moment_optional(w, *heard);
        w.flag(*elsewhere);
        if let Some(has) = w.mark(has.as_ref()) {
            w.u64(has.0);
        }
        w.list("held answers", &held.answers, UNCAPPED, |w, answer: &HeldAnswer| {
            w.u32(answer.read.0);
            value::write(w, &answer.value)
        })
    })
}

/// The server's answer to a device that asks before it runs anything,
/// from bytes.
pub fn decode_answer(bytes: &[u8]) -> Result<Answer, BytesError> {
    decode(bytes, Kind::Answer, |r| {
        let current = r.flag()?;
        let heard = read_moment_optional(r)?;
        let elsewhere = r.flag()?;
        let has = r.optional(|r| Ok(RecordId(r.u64()?)))?;
        let answers = r.list("held answers", UNCAPPED, HELD_BYTES, |r| {
            let read = ReadId(r.u32()?);
            Ok(HeldAnswer { read, value: value::read(r)? })
        })?;
        Ok(Answer { current, heard, elsewhere, has, held: Held { answers } })
    })
}

/// The server's answer to a device that asks about a send by its name, as
/// bytes. It refuses a reply past the form's bounds, as a reader would.
pub fn encode_asked(asked: &Asked) -> Result<Vec<u8>, BytesError> {
    encode(Kind::Asked, |w| match asked {
        Asked::Reply(reply) => {
            w.u8(1);
            write_reply(w, reply)
        }
        Asked::Wait => {
            w.u8(2);
            Ok(())
        }
        Asked::Offline => {
            w.u8(3);
            Ok(())
        }
    })
}

/// The server's answer to a device that asks about a send by its name,
/// from bytes.
pub fn decode_asked(bytes: &[u8]) -> Result<Asked, BytesError> {
    decode(bytes, Kind::Asked, |r| match r.u8()? {
        1 => Ok(Asked::Reply(read_reply(r)?)),
        2 => Ok(Asked::Wait),
        3 => Ok(Asked::Offline),
        found => Err(BytesError::UnknownTag { table: Table::Asked, found }),
    })
}

/// A device asks whether the copy it holds is current, as bytes: the copy
/// as it names it, or none when it holds none.
pub fn encode_ask_if_current(copy: Option<&CopyHeld>) -> Vec<u8> {
    let mut w = writer(Kind::AskIfCurrent);
    if let Some(CopyHeld { id, generation, entry }) = w.mark(copy) {
        w.u64(id.0);
        w.u32(*generation);
        write_entry_optional(&mut w, *entry);
    }
    w.finish()
}

/// A device asks whether the copy it holds is current, from bytes.
pub fn decode_ask_if_current(bytes: &[u8]) -> Result<Option<CopyHeld>, BytesError> {
    decode(bytes, Kind::AskIfCurrent, |r| {
        r.optional(|r| {
            let id = RecordId(r.u64()?);
            let generation = r.u32()?;
            let entry = read_entry_optional(r)?;
            Ok(CopyHeld { id, generation, entry })
        })
    })
}

/// A device asks about a send by its name, the id its copy made the call
/// under, as bytes.
pub fn encode_ask_about_call(call: &CallId) -> Vec<u8> {
    let mut w = writer(Kind::AskAboutCall);
    write_id(&mut w, call);
    w.finish()
}

/// A device asks about a send by its name, from bytes.
pub fn decode_ask_about_call(bytes: &[u8]) -> Result<CallId, BytesError> {
    decode(bytes, Kind::AskAboutCall, read_id)
}

/// The copy the server gives a device that takes one, or none, as bytes:
/// its record, then the values given beside it. It refuses a record that
/// does not load against `plan`, as a reader would. Whether each value
/// given fits its slot is the machine's to say as the copy's `arrive`
/// takes it.
pub fn encode_copy(plan: &Plan, copy: Option<&CopyGiven>) -> Result<Vec<u8>, BytesError> {
    encode(Kind::Copy, |w| match w.mark(copy) {
        Some(copy) => {
            write_record(w, plan, &copy.record)?;
            w.list("given values", &copy.given, UNCAPPED, |w, given: &GivenValue| {
                w.u32(given.slot.0);
                value::write(w, &given.value)?;
                write_moment(w, given.changed);
                Ok(())
            })
        }
        None => Ok(()),
    })
}

/// The copy the server gives a device that takes one, or none, from
/// bytes: its record loaded against `plan`, and the values given beside
/// it.
pub fn decode_copy(plan: &Plan, bytes: &[u8]) -> Result<Option<CopyGiven>, BytesError> {
    decode(bytes, Kind::Copy, |r| {
        r.optional(|r| {
            let record = read_record(r, plan)?;
            let given = r.list("given values", UNCAPPED, GIVEN_BYTES, |r| {
                let slot = SlotId(r.u32()?);
                let value = value::read(r)?;
                let changed = read_moment(r)?;
                Ok(GivenValue { slot, value, changed })
            })?;
            Ok(CopyGiven { record, given })
        })
    })
}

/// A send with an answer a device made at the server, arriving there
/// ([`CallArrival`]), as bytes. It refuses what a reader would: an extern
/// that is not a server-placed send with an answer in `plan`, arguments
/// that do not fit that extern's parameters, or a value past the form's
/// bounds.
pub fn encode_call_arrival(plan: &Plan, arrival: &CallArrival) -> Result<Vec<u8>, BytesError> {
    let CallArrival { call, send, arguments } = arrival;
    check_call_arrival(plan, *send, arguments)?;
    encode(Kind::CallArrival, |w| {
        w.u64(plan.name().0);
        write_id(w, call);
        w.u32(send.0);
        value::write_list(w, "call arguments", arguments, MAX_VALUE_SIZE)
    })
}

/// A send with an answer a device made at the server, arriving there
/// ([`CallArrival`]), from bytes, checked against `plan`. It refuses bytes
/// written for another plan, an extern that is not a server-placed send
/// with an answer in `plan`, or arguments that do not fit that extern's
/// parameters ([`BytesError::Load`]).
pub fn decode_call_arrival(plan: &Plan, bytes: &[u8]) -> Result<CallArrival, BytesError> {
    decode(bytes, Kind::CallArrival, |r| {
        let found_plan = PlanName(r.u64()?);
        let call = read_id(r)?;
        let send = ExternId(r.u32()?);
        let arguments = value::read_list(r, "call arguments", MAX_VALUE_SIZE)?;
        if found_plan != plan.name() {
            return Err(plan_mismatch());
        }
        check_call_arrival(plan, send, &arguments)?;
        Ok(CallArrival { call, send, arguments })
    })
}

/// Whether `send` is a server-placed send with an answer or a non-library
/// `source server` in `plan` and `arguments` fit its parameters.
fn check_call_arrival(plan: &Plan, send: ExternId, arguments: &[Value]) -> Result<(), BytesError> {
    let t = plan.tables();
    let fits = t.externs.get(send.index()).is_some_and(|row| {
        row.place == Place::Server
            && !matches!(row.by, AnsweredBy::Library(_))
            && (row.answer.is_some() || row.source)
            && t.fits_fields(arguments, row.params)
    });
    if fits { Ok(()) } else { Err(plan_mismatch()) }
}

fn plan_mismatch() -> BytesError {
    BytesError::Load(Fault {
        code: FaultCode::RecordMismatch,
        body: None,
        trip: None,
    })
}

/// A record, nested: its saved bytes' length, then the bytes. It refuses
/// one that does not load against `plan`, as [`read_record`] would.
fn write_record(w: &mut Writer, plan: &Plan, record: &Record) -> Result<(), BytesError> {
    let saved = record.save();
    let bytes = nux_wire::encode_saved(&saved).map_err(BytesError::Record)?;
    Record::load(plan, saved).map_err(BytesError::Load)?;
    w.len("record", bytes.len(), UNCAPPED)?;
    w.raw(&bytes);
    Ok(())
}

fn read_record(r: &mut Reader<'_>, plan: &Plan) -> Result<Record, BytesError> {
    let bytes = r.list("record", UNCAPPED, 1, Reader::u8)?;
    let saved = nux_wire::decode_saved(&bytes).map_err(BytesError::Record)?;
    Record::load(plan, saved).map_err(BytesError::Load)
}

/// A writer that has written the header for `kind`.
fn writer(kind: Kind) -> Writer {
    let mut w = Writer::new();
    w.raw(&MAGIC);
    w.u8(kind.byte());
    w.u16(CONVERSATION_VERSION);
    w
}

fn encode(kind: Kind, body: impl FnOnce(&mut Writer) -> Result<(), BytesError>) -> Result<Vec<u8>, BytesError> {
    let mut w = writer(kind);
    body(&mut w)?;
    Ok(w.finish())
}

/// A reader past the header, which must be this form's, of `kind`, at
/// [`CONVERSATION_VERSION`]; then `body`; then nothing left.
fn decode<'a, T>(bytes: &'a [u8], kind: Kind, body: impl FnOnce(&mut Reader<'a>) -> Result<T, BytesError>) -> Result<T, BytesError> {
    let mut r = Reader::new(bytes);
    if r.array::<4>()? != MAGIC {
        return Err(BytesError::NotConversation);
    }
    let found = r.u8()?;
    let version = r.u16()?;
    if version != CONVERSATION_VERSION {
        return Err(BytesError::UnknownVersion { found: version, known: CONVERSATION_VERSION });
    }
    if found != kind.byte() {
        return Err(BytesError::WrongKind { found, expected: kind });
    }
    let decoded = body(&mut r)?;
    r.finish()?;
    Ok(decoded)
}

fn write_flag_optional(w: &mut Writer, flag: Option<bool>) {
    if let Some(flag) = w.mark(flag) {
        w.flag(flag);
    }
}

fn read_flag_optional(r: &mut Reader<'_>) -> Result<Option<bool>, BytesError> {
    r.optional(Reader::flag)
}

fn write_entry_optional(w: &mut Writer, entry: Option<EntryId>) {
    if let Some(entry) = w.mark(entry) {
        w.u32(entry.0);
    }
}

fn read_entry_optional(r: &mut Reader<'_>) -> Result<Option<EntryId>, BytesError> {
    r.optional(|r| Ok(EntryId(r.u32()?)))
}

fn note_kind(kind: NoteKind) -> u8 {
    match kind {
        NoteKind::Started => 1,
        NoteKind::Shown => 2,
        NoteKind::Ended => 3,
    }
}

/// What is said: its number, then what its case carries.
fn write_said(w: &mut Writer, plan: &Plan, said: &Said) -> Result<(), BytesError> {
    match said {
        Said::Word { open, here, clear, closed } => {
            w.u8(1);
            write_flag_optional(w, *open);
            write_flag_optional(w, *here);
            write_flag_optional(w, *clear);
            write_moment_optional(w, *closed);
        }
        Said::Told(item) => {
            w.u8(2);
            write_known_item(w, item)?;
        }
        Said::Start { entry, fields, unsaid, at, id } => {
            w.u8(3);
            w.u32(entry.0);
            value::write_list(w, "start fields", fields, UNCAPPED)?;
            w.flag(*unsaid);
            write_moment(w, *at);
            w.u64(id.0);
        }
        Said::Opened { id, generation } => {
            w.u8(4);
            w.u64(id.0);
            w.u32(*generation);
        }
        Said::Saved { id, generation, entry, slots, at } => {
            w.u8(5);
            w.u64(id.0);
            w.u32(*generation);
            write_entry_optional(w, *entry);
            w.list("saved slots", slots, UNCAPPED, |w, (slot, held): &(SlotId, Value)| {
                w.u32(slot.0);
                value::write(w, held)
            })?;
            write_moment(w, *at);
        }
        Said::Note { entry, kind, id, at } => {
            w.u8(6);
            w.u32(entry.0);
            w.u8(note_kind(*kind));
            write_id(w, id);
            write_moment(w, *at);
        }
        Said::Send { id, generation, entry, sent, at } => {
            w.u8(7);
            w.u64(id.0);
            w.u32(*generation);
            write_entry_optional(w, *entry);
            write_sent(w, sent)?;
            write_moment(w, *at);
        }
        Said::Ending(copy) => {
            w.u8(8);
            write_record(w, plan, copy)?;
        }
    }
    Ok(())
}

fn read_said(r: &mut Reader<'_>, plan: &Plan) -> Result<Said, BytesError> {
    Ok(match r.u8()? {
        1 => {
            let open = read_flag_optional(r)?;
            let here = read_flag_optional(r)?;
            let clear = read_flag_optional(r)?;
            let closed = read_moment_optional(r)?;
            Said::Word { open, here, clear, closed }
        }
        2 => Said::Told(read_known_item(r)?),
        3 => {
            let entry = EntryId(r.u32()?);
            let fields = value::read_list(r, "start fields", UNCAPPED)?;
            let unsaid = r.flag()?;
            let at = read_moment(r)?;
            let id = RecordId(r.u64()?);
            Said::Start { entry, fields, unsaid, at, id }
        }
        4 => {
            let id = RecordId(r.u64()?);
            let generation = r.u32()?;
            Said::Opened { id, generation }
        }
        5 => {
            let id = RecordId(r.u64()?);
            let generation = r.u32()?;
            let entry = read_entry_optional(r)?;
            let slots = r.list("saved slots", UNCAPPED, SLOT_BYTES, |r| {
                let slot = SlotId(r.u32()?);
                Ok((slot, value::read(r)?))
            })?;
            let at = read_moment(r)?;
            Said::Saved { id, generation, entry, slots, at }
        }
        6 => {
            let entry = EntryId(r.u32()?);
            let kind = match r.u8()? {
                1 => NoteKind::Started,
                2 => NoteKind::Shown,
                3 => NoteKind::Ended,
                found => return Err(BytesError::UnknownTag { table: Table::NoteKind, found }),
            };
            let id = read_id(r)?;
            let at = read_moment(r)?;
            Said::Note { entry, kind, id, at }
        }
        7 => {
            let id = RecordId(r.u64()?);
            let generation = r.u32()?;
            let entry = read_entry_optional(r)?;
            let sent = read_sent(r)?;
            let at = read_moment(r)?;
            Said::Send { id, generation, entry, sent, at }
        }
        8 => Said::Ending(read_record(r, plan)?),
        found => return Err(BytesError::UnknownTag { table: Table::Said, found }),
    })
}
