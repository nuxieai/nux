//! What outlives the app's process ([`OnDisk`]), as bytes: the one value a
//! phone's host writes where a kill does not reach it, after every step,
//! and opens at its next launch.
//!
//! # The header
//!
//! | bytes | what                                                              |
//! | ----- | ----------------------------------------------------------------- |
//! | 4     | the magic, `N` `U` `X` `D` (`4e 55 58 44`)                        |
//! | 2     | the version of this form, [`DISK_VERSION`], a little-endian `u16` |
//!
//! Other magic is refused ([`DiskError::NotDisk`]), another version too
//! ([`DiskError::UnknownVersion`]). The version moves whenever the bytes
//! change: a field added, removed or reordered, a new case.
//!
//! # The fields
//!
//! The parts (whole numbers, an optional, a list, a moment) are written as
//! `nux-wire` writes them. A nested part is a `u32` length, then the bytes
//! another form writes. The fields follow in the order [`OnDisk`] declares
//! them:
//!
//! | field                  | form                                                                  |
//! | ---------------------- | --------------------------------------------------------------------- |
//! | `outbox`, unsaid       | list of: nested, `nux_conversation::bytes::encode_said`               |
//! | `outbox`, numbered     | `u64`                                                                 |
//! | `outbox`, unanswered   | list of: nested, `nux_conversation::bytes::encode_report`             |
//! | `counts`               | nested: `nux_wire::encode_counts`                                     |
//! | `marks`                | nested: `nux_wire::encode_marks`                                      |
//! | `known`                | nested: `nux_wire::encode_known`                                      |
//! | `closed_at`            | optional moment                                                       |
//! | `ended`                | optional: the record's id, a `u64`; its generation, a `u32`           |
//! | `told`                 | optional: the record's id, a `u64`; its generation, a `u32`           |
//! | `heard_of`             | optional: the record's id, a `u64`                                    |
//! | `given`                | optional: nested, `nux_wire::encode_saved`                            |
//! | `call_arrivals`        | (v2+) list of: nested, `nux_conversation::bytes::encode_call_arrival` |
//!
//! Version 1 disks omit `call_arrivals` and open with an empty list.
//! Nothing may follow the last field. A list has no bound but the bytes:
//! its length is checked against the bytes left before anything is made
//! for it.
//!
//! # What opening promises
//!
//! Opening ([`OnDisk::load`]) reads the bytes against the plan the device
//! runs: an ending in the outbox is a copy that loads against it, and the
//! counts and marks load against it (`Counts::load`, `Marks::load`).
//! What it has said and not had answered carries numbers the outbox could
//! have left: none, or a run that starts at one or more, goes up by one
//! from each item to the next (staying at `u64::MAX` once there), and ends
//! at the last number it gave ([`DiskError::Numbering`]). What it knows and the record it
//! was given are read as `nux-wire` reads them, and loaded by whoever uses
//! them. Opening never panics. Encoding ([`OnDisk::encode`]) refuses what
//! opening would, so whatever encodes opens.

use core::fmt;
use std::collections::VecDeque;

use nux_conversation::bytes::{self as conversation, BytesError};
use nux_conversation::{CallArrival, ItemNumber, Said};
use nux_machine::{CallId, Counts, Fault, Known, Marks, RecordId};
use primer_plan::Plan;
use primer_plan::bytes::FormError;
use nux_wire::WireError;
use nux_wire::part::{read_moment_optional, write_moment_optional};

use super::{Knows, OnDisk};
use crate::outbox::Outbox;

/// The version of this form every encoding carries in its header.
///
/// Version 1 omits `call_arrivals`; [`OnDisk::load`] still accepts version 1
/// and opens it with no persisted call arrivals.
pub const DISK_VERSION: u16 = 2;

/// The earliest version [`OnDisk::load`] accepts for backward compatibility.
const DISK_VERSION_V1: u16 = 1;

/// The first four bytes of everything a device keeps on disk.
pub const DISK_MAGIC: [u8; 4] = *b"PRMD";

type Reader<'a> = primer_plan::bytes::Reader<'a, DiskError>;
type Writer = primer_plan::bytes::Writer<DiskError>;

/// The bound on a list or a nested part: none but the bytes.
const UNCAPPED: u32 = u32::MAX;

/// The fewest bytes a nested part takes: its length.
const NESTED_BYTES: usize = 4;

/// Which nested part `nux-wire` writes did not write, read or load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskPart {
    Counts,
    Marks,
    Known,
    Given,
}

/// Why what is on disk did not encode, or bytes did not open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiskError {
    /// The bytes do not start with [`DISK_MAGIC`].
    NotDisk,
    /// The header names a version this reader does not read.
    UnknownVersion { found: u16, known: u16 },
    /// An item of the outbox did not write or read
    /// (`nux_conversation::bytes`).
    Said(BytesError),
    /// A persisted call arrival did not write or read
    /// (`nux_conversation::bytes::encode_call_arrival` / `decode_call_arrival`).
    CallArrival(BytesError),
    /// Two persisted call arrivals carry the same call id.
    DuplicateCall,
    /// The numbers kept as unanswered are not ones the outbox could have
    /// given.
    Numbering,
    /// A nested part `nux-wire` writes did not write or read.
    Part { part: DiskPart, error: WireError },
    /// The counts or the marks did not load against the plan.
    Load { part: DiskPart, fault: Fault },
    /// A part of the form did not read or write: cut short, bytes left
    /// over, a length past its bound, a yes or no that is neither.
    Form(FormError),
}

impl fmt::Display for DiskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DiskError::NotDisk => write!(f, "not what a device keeps on disk: the magic is not PRMD"),
            DiskError::UnknownVersion { found, known } => write!(f, "version {found}; this reader reads {known}"),
            DiskError::Said(error) => write!(f, "an item of the outbox: {error}"),
            DiskError::CallArrival(error) => write!(f, "a persisted call arrival: {error}"),
            DiskError::DuplicateCall => write!(f, "two persisted call arrivals carry the same call id"),
            DiskError::Numbering => write!(f, "the unanswered items carry numbers the outbox could not have given"),
            DiskError::Part { part, error } => write!(f, "{part:?}: {error}"),
            DiskError::Load { part, fault } => write!(f, "{part:?} do not load: {fault:?}"),
            DiskError::Form(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for DiskError {}

impl From<FormError> for DiskError {
    fn from(error: FormError) -> DiskError {
        DiskError::Form(error)
    }
}

impl<K: Knows> OnDisk<K> {
    /// What outlives the process, as bytes, for a device that runs `plan`.
    /// It refuses what opening would: an outbox item that does not encode
    /// (an ending whose copy does not load against `plan` among them),
    /// unanswered numbers out of order, counts or marks that do not load
    /// against `plan`, or a part past `nux-wire`'s bounds.
    pub fn encode(&self, plan: &Plan) -> Result<Vec<u8>, DiskError> {
        let OnDisk {
            outbox,
            counts,
            marks,
            known,
            closed_at,
            ended,
            told,
            heard_of,
            given,
            call_arrivals,
        } = self;
        let mut w = Writer::new();
        w.raw(&DISK_MAGIC);
        w.u16(DISK_VERSION);
        let unsaid: Vec<&Said> = outbox.unsaid().iter().collect();
        w.list("unsaid", &unsaid, UNCAPPED, |w, said| nested_said(w, conversation::encode_said(plan, said)))?;
        w.u64(outbox.numbered().0);
        if !Outbox::numbering_holds(outbox.numbered(), outbox.unanswered()) {
            return Err(DiskError::Numbering);
        }
        w.list("unanswered", outbox.unanswered(), UNCAPPED, |w, (number, said)| {
            nested_said(w, conversation::encode_report(plan, *number, said))
        })?;
        Counts::load(plan, counts.clone()).map_err(|fault| DiskError::Load { part: DiskPart::Counts, fault })?;
        nested(&mut w, DiskPart::Counts, nux_wire::encode_counts(counts))?;
        Marks::load(plan, marks.clone()).map_err(|fault| DiskError::Load { part: DiskPart::Marks, fault })?;
        nested(&mut w, DiskPart::Marks, nux_wire::encode_marks(marks))?;
        nested(&mut w, DiskPart::Known, nux_wire::encode_known(known.known()))?;
        write_moment_optional(&mut w, *closed_at);
        write_generation_optional(&mut w, *ended);
        write_generation_optional(&mut w, *told);
        if let Some(record) = w.mark(*heard_of) {
            w.u64(record.0);
        }
        if let Some(given) = w.mark(given.as_ref()) {
            nested(&mut w, DiskPart::Given, nux_wire::encode_saved(given))?;
        }
        check_unique_calls(call_arrivals)?;
        w.list("call_arrivals", call_arrivals, UNCAPPED, |w, arrival| {
            nested_call_arrival(w, conversation::encode_call_arrival(plan, arrival))
        })?;
        Ok(w.finish())
    }
}

impl OnDisk<Known> {
    /// What outlives the process, opened from `bytes` for a device that
    /// runs `plan` ([`OnDisk::encode`]).
    pub fn load(plan: &Plan, bytes: &[u8]) -> Result<OnDisk<Known>, DiskError> {
        let mut r = Reader::new(bytes);
        if r.array::<4>()? != DISK_MAGIC {
            return Err(DiskError::NotDisk);
        }
        let version = r.u16()?;
        if version != DISK_VERSION && version != DISK_VERSION_V1 {
            return Err(DiskError::UnknownVersion { found: version, known: DISK_VERSION });
        }
        let unsaid = r.list("unsaid", UNCAPPED, NESTED_BYTES, |r| read_said(r, |bytes| conversation::decode_said(plan, bytes)))?;
        let numbered = ItemNumber(r.u64()?);
        let unanswered = r.list("unanswered", UNCAPPED, NESTED_BYTES, |r| read_said(r, |bytes| conversation::decode_report(plan, bytes)))?;
        if !Outbox::numbering_holds(numbered, &unanswered) {
            return Err(DiskError::Numbering);
        }
        let counts = read_nested(&mut r, DiskPart::Counts, nux_wire::decode_counts)?;
        let counts = Counts::load(plan, counts).map_err(|fault| DiskError::Load { part: DiskPart::Counts, fault })?;
        let marks = read_nested(&mut r, DiskPart::Marks, nux_wire::decode_marks)?;
        let marks = Marks::load(plan, marks).map_err(|fault| DiskError::Load { part: DiskPart::Marks, fault })?;
        let known = read_nested(&mut r, DiskPart::Known, nux_wire::decode_known)?;
        let closed_at = read_moment_optional(&mut r)?;
        let ended = read_generation_optional(&mut r)?;
        let told = read_generation_optional(&mut r)?;
        let heard_of = r.optional(|r| Ok(RecordId(r.u64()?)))?;
        let given = r.optional(|r| read_nested(r, DiskPart::Given, nux_wire::decode_saved))?;
        let call_arrivals = if version >= DISK_VERSION {
            let arrivals = r.list("call_arrivals", UNCAPPED, NESTED_BYTES, |r| {
                read_call_arrival(r, |bytes| conversation::decode_call_arrival(plan, bytes))
            })?;
            check_unique_calls(&arrivals)?;
            arrivals
        } else {
            Vec::new()
        };
        r.finish()?;
        Ok(OnDisk {
            outbox: Outbox::kept(VecDeque::from(unsaid), numbered, unanswered),
            counts,
            marks,
            known,
            closed_at,
            ended,
            told,
            heard_of,
            given,
            call_arrivals,
        })
    }
}

fn write_generation_optional(w: &mut Writer, held: Option<(RecordId, u32)>) {
    if let Some((record, generation)) = w.mark(held) {
        w.u64(record.0);
        w.u32(generation);
    }
}

fn read_generation_optional(r: &mut Reader<'_>) -> Result<Option<(RecordId, u32)>, DiskError> {
    r.optional(|r| Ok((RecordId(r.u64()?), r.u32()?)))
}

/// An outbox item, nested: its length, then the bytes
/// `nux_conversation::bytes` wrote.
fn nested_said(w: &mut Writer, bytes: Result<Vec<u8>, BytesError>) -> Result<(), DiskError> {
    let bytes = bytes.map_err(DiskError::Said)?;
    w.len("said", bytes.len(), UNCAPPED)?;
    w.raw(&bytes);
    Ok(())
}

fn read_said<T>(r: &mut Reader<'_>, read: impl FnOnce(&[u8]) -> Result<T, BytesError>) -> Result<T, DiskError> {
    let bytes = r.list("said", UNCAPPED, 1, Reader::u8)?;
    read(&bytes).map_err(DiskError::Said)
}

fn check_unique_calls(call_arrivals: &[CallArrival]) -> Result<(), DiskError> {
    let mut seen: Vec<CallId> = call_arrivals.iter().map(|arrival| arrival.call).collect();
    primer_plan::compact_sort::sort(&mut seen);
    if seen.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(DiskError::DuplicateCall);
    }
    Ok(())
}

/// A persisted call arrival, nested: its length, then the bytes
/// `nux_conversation::bytes::encode_call_arrival` wrote.
fn nested_call_arrival(w: &mut Writer, bytes: Result<Vec<u8>, BytesError>) -> Result<(), DiskError> {
    let bytes = bytes.map_err(DiskError::CallArrival)?;
    w.len("call_arrival", bytes.len(), UNCAPPED)?;
    w.raw(&bytes);
    Ok(())
}

fn read_call_arrival<T>(r: &mut Reader<'_>, read: impl FnOnce(&[u8]) -> Result<T, BytesError>) -> Result<T, DiskError> {
    let bytes = r.list("call_arrival", UNCAPPED, 1, Reader::u8)?;
    read(&bytes).map_err(DiskError::CallArrival)
}

/// A part `nux-wire` wrote, nested: its length, then its bytes.
fn nested(w: &mut Writer, part: DiskPart, bytes: Result<Vec<u8>, WireError>) -> Result<(), DiskError> {
    let bytes = bytes.map_err(|error| DiskError::Part { part, error })?;
    w.len("nested", bytes.len(), UNCAPPED)?;
    w.raw(&bytes);
    Ok(())
}

/// A nested part, read by `nux-wire`, which checks its own header and
/// refuses bytes left over inside it.
fn read_nested<T>(r: &mut Reader<'_>, part: DiskPart, read: impl FnOnce(&[u8]) -> Result<T, WireError>) -> Result<T, DiskError> {
    let bytes = r.list("nested", UNCAPPED, 1, Reader::u8)?;
    read(&bytes).map_err(|error| DiskError::Part { part, error })
}
