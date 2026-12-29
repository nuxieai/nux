//! The byte form of the Nux machine's saved state: a record as saved, one
//! person's counts, a host's task marks, what a record knows, a lone
//! value, and what a host has counted of the person's tracks. A record leaves one process as these bytes and loads in another,
//! on a phone or on the server, and steps the same.
//!
//! This comment is the form. An SDK that writes or reads these bytes in its
//! own language follows it, and the vectors in `tests/vectors/` are its
//! test: an encoder is right when it makes the same bytes for the same
//! values.
//!
//! # What decoding promises
//!
//! Decoding promises only well-formed bytes. `Record::load` promises the
//! record is safe to step. Neither promises the record is one this plan
//! could have produced. A host that takes bytes from a client still decides
//! what to believe.
//!
//! Decoding needs no plan. The bytes carry their own lengths, and checking a
//! record against its plan stays with `Record::load`, `Counts::load` and
//! `Marks::load`, which refuse and never repair.
//!
//! # The header
//!
//! Everything encoded starts with the same 7 bytes:
//!
//! | bytes | what                                                        |
//! | ----- | ----------------------------------------------------------- |
//! | 4     | the magic, `N` `U` `X` `W` (`4e 55 58 57`)                  |
//! | 1     | the kind: what follows (table below)                        |
//! | 2     | the format version, [`WIRE_VERSION`], a little-endian `u16` |
//!
//! | kind | what follows              | functions                           |
//! | ---- | ------------------------- | ----------------------------------- |
//! | 1    | a record as saved         | [`encode_saved`], [`decode_saved`]   |
//! | 2    | one person's counts       | [`encode_counts`], [`decode_counts`] |
//! | 3    | a host's task marks       | [`encode_marks`], [`decode_marks`]   |
//! | 4    | what a record knows       | [`encode_known`], [`decode_known`]   |
//! | 5    | a lone value              | [`encode_value`], [`decode_value`]   |
//! | 6    | a host's tally of tracks  | [`encode_tally`], [`decode_tally`]   |
//!
//! A reader checks the magic, then the version, then the kind, and reads no
//! further when one is not what it expects: other magic is
//! [`WireError::NotNux`], another version [`WireError::UnknownVersion`],
//! another kind [`WireError::WrongKind`]. One version covers all six
//! kinds. It moves whenever the bytes of any of them change: a field added,
//! removed or reordered, a new case, a new code. A reader reads its own
//! version only.
//!
//! After the last field nothing may follow: bytes left over are
//! [`WireError::Trailing`], so two different byte strings never decode to
//! the same thing.
//!
//! # The parts
//!
//! Every whole number is little-endian, at its full width, with no
//! variable-length encoding.
//!
//! | part          | bytes                                                                      |
//! | ------------- | -------------------------------------------------------------------------- |
//! | `u8`          | 1                                                                          |
//! | `u16`         | 2                                                                          |
//! | `u32`         | 4                                                                          |
//! | `u64`         | 8                                                                          |
//! | `i64`         | 8, two's complement                                                        |
//! | number        | 8: the bits of an IEEE 754 double, as a `u64`. `-0.0` is written as `-0.0`. Bits that are not a finite number are refused ([`WireError::BadNumber`]) |
//! | yes or no     | 1: `0` for no, `1` for yes, any other byte refused ([`WireError::BadFlag`]) |
//! | optional      | a mark, 1 byte, `0` when there is nothing, `1` when the inside follows; any other byte refused ([`WireError::BadFlag`]) |
//! | text          | a `u32` length in bytes, then that many bytes of UTF-8 ([`WireError::BadText`] when they are not) |
//! | list          | a `u32` count, then each item                                              |
//! | moment        | an `i64`: whole milliseconds since the Unix epoch                          |
//! | row number    | a `u32`: a row of one of the plan's tables (an entry, a route, a task, a send's declaration, a goal, a type) |
//! | id            | 20: the record's id, a `u64`; its generation, a `u32`; the number from its counter, a `u64` |
//!
//! # A value
//!
//! A value is one tag byte, then its body:
//!
//! | tag | case       | body                                                              |
//! | --- | ---------- | ----------------------------------------------------------------- |
//! | 1   | number     | a number, 8 bytes                                                 |
//! | 2   | yes or no  | a yes or no, 1 byte                                               |
//! | 3   | text       | a text                                                            |
//! | 4   | `none`     | nothing                                                           |
//! | 5   | `some`     | the value it holds                                                |
//! | 6   | shape      | a list of its fields' values, by position; no names               |
//! | 7   | list       | a list of its values                                              |
//! | 9   | duration   | an `i64` of whole milliseconds                                    |
//! | 10  | moment     | an `i64` of whole milliseconds since the Unix epoch               |
//!
//! An enum's value is a text, its word. Tag 8 is retired: it, a tag 0 and
//! a tag above 10 are refused ([`WireError::UnknownTag`]). A shape holds no
//! field names: they are positions under the plan the record names by hash
//! and version, so reading which field is which needs that plan.
//!
//! Depth counts as the machine measures a value: a value with nothing
//! inside is depth 1, and a `some`, shape or list is one deeper than the
//! deepest value in it. A value deeper than `MAX_VALUE_DEPTH` (32) is
//! refused ([`WireError::TooDeep`]), when reading and when writing.
//!
//! For example, the number 1 as a lone value is the header
//! `4e 55 58 57 05 04 00`, then `01`, then `00 00 00 00 00 00 f0 3f`.
//!
//! # A record as saved
//!
//! A record's fields, in this order:
//!
//! | field         | form                                                                  |
//! | ------------- | --------------------------------------------------------------------- |
//! | `plan`        | `u64`: the plan's name, its hash                                      |
//! | `version`     | `u32`: the published version it was started on                       |
//! | `id`          | `u64`                                                                 |
//! | `generation`  | `u32`                                                                 |
//! | `counter`     | `u64`                                                                 |
//! | `entry`       | optional row number                                                   |
//! | `slots`       | list of values, one per root slot in the plan's order                 |
//! | `presented`   | list, bottom first, of: the route's row number, then its instance as a `u64` |
//! | `first_shown` | optional moment                                                       |
//! | `ended`       | optional ending (below)                                               |
//! | `sends`       | list of told sends (below)                                            |
//! | `mutations`   | list, one per mutation row, of a mutation's place (below)             |
//! | `reads`       | list, one per read row, of a read's place (below)                     |
//! | `now`         | optional moment                                                       |
//! | `known`       | what it knows (below)                                                 |
//! | `stamps`      | list of optional moments, one per derive row                          |
//! | `tasks`       | list of tasks (below), one per task row                               |
//! | `owed`        | optional: the owed entry's arguments, a list of values; then `from`, a moment |
//! | `open`           | yes or no                                                             |
//! | `given`          | yes or no                                                             |
//! | `unsaid`         | yes or no                                                             |
//! | `held_exposures` | list of held exposures (below)                                        |
//!
//! **An ending** is its number, then what its case carries:
//!
//! | number | ending      | then                                        |
//! | ------ | ----------- | ------------------------------------------- |
//! | 1      | finished    | nothing                                     |
//! | 2      | exited      | nothing                                     |
//! | 3      | a fault     | the fault code's number, 1 byte (below)     |
//! | 4      | answered    | a list of values: the answer's fields       |
//! | 5      | failed      | a failure (below)                           |
//! | 6      | unstarted   | nothing                                     |
//!
//! | number | fault code             |
//! | ------ | ---------------------- |
//! | 1      | `plan.unreadable`      |
//! | 2      | `plan.needs`           |
//! | 3      | `record.mismatch`      |
//! | 4      | `record.full`          |
//! | 5      | `action.check`         |
//! | 6      | `engine.failed`        |
//! | 7      | `engine.deadline`      |
//! | 8      | `first_frame.deadline` |
//!
//! **A failure** is its code's number, 1 byte; then its reason, a text;
//! then its message, a text.
//!
//! | number | failure code |
//! | ------ | ------------ |
//! | 1      | `offline`    |
//! | 2      | `timeout`    |
//! | 3      | `refused`    |
//! | 4      | `shape`      |
//! | 5      | `error`      |
//!
//! **A told send** is its id; its declaration's row number; its arguments,
//! a list of values; and its cause, optional: the task's row number, the
//! moment it was armed, the moment it was due, and its index among the
//! action's told sends, a `u32`.
//!
//! **A held exposure** is its `assigned(...)` read's row number (`u32`); its
//! `exposed(...)` declaration's row number (`u32`); its arguments, a list of
//! values; and its cause, optional, as in a told send.
//!
//! **A mutation's place** is its value, an optional value; its failure,
//! an optional failure; its sends out, a list of: an id, then the
//! declaration's row number; and its sends waiting, a list of: the
//! declaration's row number, then the arguments, a list of values.
//!
//! **A read's place** is, in order: `value`, an optional value; `answers`,
//! an optional value; `failure`, an optional failure; `failed_for`, an
//! optional value; `out`, an optional id; `out_for`, an optional value;
//! `refresh`, a yes or no.
//!
//! **A task** is its state's number and what the state carries, then
//! `fired`, an optional moment, then `key`, an optional value:
//!
//! | number | state | then                                         |
//! | ------ | ----- | -------------------------------------------- |
//! | 1      | idle  | nothing                                      |
//! | 2      | armed | `at`, a moment; then `due`, an optional moment |
//! | 3      | due   | `at`, a moment                               |
//! | 4      | spent | nothing                                      |
//!
//! # What a record knows
//!
//! Its resources, a list, one per resource row; its facts, a list, one per
//! fact row; then `here`, a fact; then `clear`, a fact.
//!
//! **A resource** is its state's number and what the state carries, then
//! `changed`, an optional moment:
//!
//! | number | state   | then      |
//! | ------ | ------- | --------- |
//! | 1      | loading | nothing   |
//! | 2      | ready   | a value   |
//! | 3      | failed  | nothing   |
//! | 4      | open    | nothing   |
//!
//! **A fact** is its value; then `changed`, an optional moment; then
//! `became_true`, an optional moment.
//!
//! # Counts
//!
//! `plan`, a `u64`; `now`, an optional moment; then the entries, a list,
//! one per entry row, each: `starts`, a `u64`; `last_start`, an optional
//! moment; `first_shown`, an optional moment; `open`, a yes or no; `said`,
//! a yes or no.
//!
//! # Marks
//!
//! A list of yes or no, one per task row.
//!
//! # A tally
//!
//! What one host has counted of the person's `track`s for the plan's
//! `count` facts (`nux_machine::Tally`). It names no plan: a count is kept
//! by its event and span, and a track by its name, so it outlives a new
//! version of the plan. Its fields, in this order:
//!
//! | field    | form                                                        |
//! | -------- | ----------------------------------------------------------- |
//! | `told`   | list, in the order first told, of: `event`, a text; `within`, an optional `i64` of whole milliseconds; `number`, a `u64`; `through`, a `u64`, the last of the host's item numbers the number holds; `at`, a moment, when it was told on the host's clock |
//! | `own`    | list, in the order made, of tracks with their moments: `name`, a text; `at`, a moment; then its place (below) |
//! | `folded` | list, in the order each name first folded, of: `name`, a text; `numbered`, a list, lowest first, of an item number, a `u64`, then how many folded tracks have it, a `u64`; `waiting`, a list of ids, the told sends of folded tracks not said yet |
//!
//! **A track's place** is its number, then what it carries:
//!
//! | number | place    | then                                      |
//! | ------ | -------- | ----------------------------------------- |
//! | 1      | numbered | the item number it was said under, a `u64` |
//! | 2      | waiting  | the id of its told send, not said yet     |
//!
//! # Parts other forms are built from
//!
//! A form built on this one (what a server keeps, what a device and the
//! server say to each other, what a device keeps on disk) writes the
//! machine's values with this form's parts, from [`part`], and adds no
//! header of its own to them. Besides the parts above (a moment, an id, a
//! told send, a failure), two are written only by such forms:
//!
//! **A reply** is its number, then what its case carries:
//!
//! | number | reply   | then                               |
//! | ------ | ------- | ---------------------------------- |
//! | 1      | value   | a list of values: its fields       |
//! | 2      | failure | a failure                          |
//!
//! **A known item** is its number, then what its case carries:
//!
//! | number | item     | then                                                                 |
//! | ------ | -------- | -------------------------------------------------------------------- |
//! | 1      | resource | its row number; its state, as a resource's state above, number and value; `changed`, a moment |
//! | 2      | fact     | which fact (below); its value; `changed`, a moment; `became_true`, an optional moment |
//!
//! Which fact is `1` for `here`, `2` for `clear`, or `3` then the fact's
//! row number.
//!
//! # Bounds
//!
//! Each length is read, then checked against its bound
//! ([`WireError::TooLong`]), then against the bytes left
//! ([`WireError::Truncated`]), before anything is made for it. The bounds
//! are the machine's own, from `primer_plan::limits`, and never tighter than
//! what the machine allows, so every record a step returns encodes. A
//! writer refuses what a reader would, so whatever encodes decodes.
//!
//! | length                                       | at most            |
//! | -------------------------------------------- | ------------------ |
//! | a text, in bytes; a shape's fields; a list's items; an answer's fields; a reply's fields; a waiting send's arguments; a failure's reason or message | `MAX_VALUE_SIZE`   |
//! | a record's slots                             | `MAX_STATE_SIZE`   |
//! | presented                                    | `MAX_PRESENTED`    |
//! | told sends                                   | `MAX_SENDS`        |
//! | a told send's arguments                      | `MAX_SENDS_SIZE`   |
//! | held exposures                               | `MAX_SENDS`        |
//! | a held exposure's arguments                  | `MAX_SENDS_SIZE`   |
//! | mutations                                    | `MAX_MUTATIONS`    |
//! | a mutation's sends out; its sends waiting    | `MAX_OUT`          |
//! | reads                                        | `MAX_READS`        |
//! | stamps; counts' entries                      | `MAX_PLAN_SIZE`    |
//! | tasks; marks                                 | `MAX_TASKS`        |
//! | the owed entry's arguments                   | `MAX_EVENT_SIZE`   |
//! | resources; facts                             | `MAX_KNOWN_SIZE`   |
//! | a tally's event or name, in bytes            | `MAX_VALUE_SIZE`   |
//!
//! A tally's lists have no bound of their own (a tally is not capped):
//! each is checked against the bytes left only.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

mod codes;
mod counts;
mod known;
pub mod part;
mod record;
mod tally;

use core::fmt;

use nux_machine::{Counts, Known, Marks, Saved, Tally};
use primer_plan::Value;
use primer_plan::bytes::{FormError, value};

/// The reader and writer of the form's parts, and the value form, are the
/// plan's (`primer_plan::bytes`): one form for a value wherever it is held.
pub(crate) type Reader<'a> = primer_plan::bytes::Reader<'a, WireError>;
pub(crate) type Writer = primer_plan::bytes::Writer<WireError>;

/// The format version carried by non-record kinds (`Counts`, `Marks`, `Known`,
/// `Value`, `Tally`) and legacy `Kind::Record` encodings without retry state.
pub const WIRE_VERSION: u16 = 7;

/// Legacy `Kind::Record` wire format version (no read retry fields).
pub const RECORD_WIRE_VERSION_V7: u16 = 7;

/// Extended `Kind::Record` wire format version adding `ReadRecord` retry
/// state (`retry_attempts`, `retry_at`, `retry_for`).
pub const RECORD_WIRE_VERSION_V8: u16 = 8;

/// Maximum wire format version permitted when encoding a [`Saved`] record.
///
/// Supports staged reader-first rollouts across deployed services:
/// - [`RecordWireVersion::V7`]: emits v7 bytes and refuses any record whose
///   reads carry active retry state (preventing silent data loss).
/// - [`RecordWireVersion::V8`]: emits v7 when all reads have zero retry state
///   and v8 when any read carries active retry state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordWireVersion {
    V7,
    V8,
}

/// The first four bytes of everything encoded.
pub const MAGIC: [u8; 4] = *b"PRMW";

/// The header's length: the magic, the kind and the version.
pub const HEADER_LEN: usize = 7;

/// What an encoding holds, named by the header's kind byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Record,
    Counts,
    Marks,
    Known,
    Value,
    Tally,
}

impl Kind {
    /// Its byte in the header.
    pub fn byte(self) -> u8 {
        match self {
            Kind::Record => 1,
            Kind::Counts => 2,
            Kind::Marks => 3,
            Kind::Known => 4,
            Kind::Value => 5,
            Kind::Tally => 6,
        }
    }
}

/// Which table a tag that names no case was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Value,
    Ending,
    FaultCode,
    FailureCode,
    TaskState,
    ResourceState,
    /// A track's place in a tally.
    Item,
    /// A known item's case ([`part`]).
    KnownItem,
    /// Which fact a known item gives ([`part`]).
    KnownFact,
    /// A reply's case ([`part`]).
    Reply,
}

/// Why bytes did not decode, or a value did not encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// The bytes ended first: `needed` more were wanted where `left` were.
    Truncated { needed: usize, left: usize },
    /// The bytes do not start with [`MAGIC`].
    NotNux,
    /// The header names another kind than the one asked for.
    WrongKind { found: u8, expected: Kind },
    /// The header names a format version this reader does not read.
    UnknownVersion { found: u16, known: u16 },
    /// Bytes were left after the last field.
    Trailing { left: usize },
    /// A length past the form's bound for that field.
    TooLong { field: &'static str, length: u64, most: u32 },
    /// A value nested deeper than `MAX_VALUE_DEPTH`.
    TooDeep { most: u32 },
    /// A number no case of `table` has.
    UnknownTag { table: Table, found: u8 },
    /// A yes or no, or an optional's mark, that is neither 0 nor 1.
    BadFlag { found: u8 },
    /// A text that is not UTF-8.
    BadText,
    /// A number whose bits are not a finite number.
    BadNumber { bits: u64 },
    /// Encoding at `version` cannot represent active read retry state without
    /// silent data loss.
    UnsupportedRetryState { version: u16 },
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Truncated { needed, left } => write!(f, "cut short: {needed} bytes needed, {left} left"),
            WireError::NotNux => write!(f, "not Nux bytes: the magic is not PRMW"),
            WireError::WrongKind { found, expected } => {
                write!(f, "kind {found} where {expected:?} (kind {}) was asked for", expected.byte())
            }
            WireError::UnknownVersion { found, known } => write!(f, "format version {found}; this reader reads {known}"),
            WireError::Trailing { left } => write!(f, "{left} bytes left after the last field"),
            WireError::TooLong { field, length, most } => write!(f, "{field}: length {length}, at most {most}"),
            WireError::TooDeep { most } => write!(f, "a value nested deeper than {most}"),
            WireError::UnknownTag { table, found } => write!(f, "{table:?}: no case numbered {found}"),
            WireError::BadFlag { found } => write!(f, "a yes or no of {found}, not 0 or 1"),
            WireError::BadText => write!(f, "a text that is not UTF-8"),
            WireError::BadNumber { bits } => write!(f, "the bits {bits:#018x} are not a finite number"),
            WireError::UnsupportedRetryState { version } => {
                write!(f, "record format version {version} cannot encode active read retry state")
            }
        }
    }
}

impl std::error::Error for WireError {}

/// A part of the form that did not read or write, as this form's error.
impl From<FormError> for WireError {
    fn from(error: FormError) -> WireError {
        match error {
            FormError::Truncated { needed, left } => WireError::Truncated { needed, left },
            FormError::Trailing { left } => WireError::Trailing { left },
            FormError::TooLong { field, length, most } => WireError::TooLong { field, length, most },
            FormError::TooDeep { most } => WireError::TooDeep { most },
            FormError::UnknownValueTag { found } => WireError::UnknownTag {
                table: Table::Value,
                found,
            },
            FormError::BadFlag { found } => WireError::BadFlag { found },
            FormError::BadText => WireError::BadText,
            FormError::BadNumber { bits } => WireError::BadNumber { bits },
        }
    }
}

/// A writer that has written the header for `kind` at `version`.
pub(crate) fn writer_version(kind: Kind, version: u16) -> Writer {
    let mut writer = Writer::new();
    writer.raw(&MAGIC);
    writer.u8(kind.byte());
    writer.u16(version);
    writer
}

/// A writer that has written the header for `kind` at [`WIRE_VERSION`].
pub(crate) fn writer(kind: Kind) -> Writer {
    writer_version(kind, WIRE_VERSION)
}

/// A reader past the header, which must be this form's, of `kind`, at
/// [`WIRE_VERSION`]. It reads no further when the header is not.
fn open(bytes: &[u8], kind: Kind) -> Result<Reader<'_>, WireError> {
    let mut reader = Reader::new(bytes);
    if bytes.len() < HEADER_LEN {
        return Err(WireError::Truncated {
            needed: HEADER_LEN,
            left: bytes.len(),
        });
    }
    if reader.array::<4>()? != MAGIC {
        return Err(WireError::NotNux);
    }
    let found_kind = reader.u8()?;
    let version = reader.u16()?;
    if version != WIRE_VERSION {
        return Err(WireError::UnknownVersion {
            found: version,
            known: WIRE_VERSION,
        });
    }
    if found_kind != kind.byte() {
        return Err(WireError::WrongKind {
            found: found_kind,
            expected: kind,
        });
    }
    Ok(reader)
}

/// A reader past the header for `Kind::Record`, accepting both
/// [`RECORD_WIRE_VERSION_V7`] and [`RECORD_WIRE_VERSION_V8`] and refusing all
/// other versions fail-closed.
fn open_record(bytes: &[u8]) -> Result<(Reader<'_>, u16), WireError> {
    let mut reader = Reader::new(bytes);
    if bytes.len() < HEADER_LEN {
        return Err(WireError::Truncated {
            needed: HEADER_LEN,
            left: bytes.len(),
        });
    }
    if reader.array::<4>()? != MAGIC {
        return Err(WireError::NotNux);
    }
    let found_kind = reader.u8()?;
    let version = reader.u16()?;
    if version != RECORD_WIRE_VERSION_V7 && version != RECORD_WIRE_VERSION_V8 {
        return Err(WireError::UnknownVersion {
            found: version,
            known: RECORD_WIRE_VERSION_V8,
        });
    }
    if found_kind != Kind::Record.byte() {
        return Err(WireError::WrongKind {
            found: found_kind,
            expected: Kind::Record,
        });
    }
    Ok((reader, version))
}

fn encode(kind: Kind, body: impl FnOnce(&mut Writer) -> Result<(), WireError>) -> Result<Vec<u8>, WireError> {
    let mut writer = writer(kind);
    body(&mut writer)?;
    Ok(writer.finish())
}

fn decode<'a, T>(bytes: &'a [u8], kind: Kind, body: impl FnOnce(&mut Reader<'a>) -> Result<T, WireError>) -> Result<T, WireError> {
    let mut reader = open(bytes, kind)?;
    let decoded = body(&mut reader)?;
    reader.finish()?;
    Ok(decoded)
}

/// A record as saved, as bytes, gated by `version`:
/// - [`RecordWireVersion::V7`] always writes header version `7` and returns
///   [`WireError::UnsupportedRetryState`] if any read holds active retry state.
/// - [`RecordWireVersion::V8`] writes header version `7` when all reads have
///   zero retry state and header version `8` when any read holds active retry
///   state.
pub fn encode_saved_version(saved: &Saved, version: RecordWireVersion) -> Result<Vec<u8>, WireError> {
    let has_retry = saved.reads.iter().any(nux_machine::ReadRecord::has_retry_state);
    let header_version = match (version, has_retry) {
        (RecordWireVersion::V7, true) => {
            return Err(WireError::UnsupportedRetryState {
                version: RECORD_WIRE_VERSION_V7,
            });
        }
        (RecordWireVersion::V7, false) | (RecordWireVersion::V8, false) => RECORD_WIRE_VERSION_V7,
        (RecordWireVersion::V8, true) => RECORD_WIRE_VERSION_V8,
    };
    let mut writer = writer_version(Kind::Record, header_version);
    record::write_saved(&mut writer, saved, header_version)?;
    Ok(writer.finish())
}

/// A record as saved, as bytes (using [`RecordWireVersion::V8`], writing
/// header version `7` when no read has retry state and `8` when any read does).
pub fn encode_saved(saved: &Saved) -> Result<Vec<u8>, WireError> {
    encode_saved_version(saved, RecordWireVersion::V8)
}

/// A record as saved, from bytes (dual-reading v7 and v8). Load it with
/// `Record::load` before stepping it.
pub fn decode_saved(bytes: &[u8]) -> Result<Saved, WireError> {
    let (mut reader, version) = open_record(bytes)?;
    let decoded = record::read_saved(&mut reader, version)?;
    reader.finish()?;
    Ok(decoded)
}

/// One person's counts, as bytes.
pub fn encode_counts(counts: &Counts) -> Result<Vec<u8>, WireError> {
    encode(Kind::Counts, |w| counts::write_counts(w, counts))
}

/// One person's counts, from bytes. Load them with `Counts::load`.
pub fn decode_counts(bytes: &[u8]) -> Result<Counts, WireError> {
    decode(bytes, Kind::Counts, counts::read_counts)
}

/// A host's task marks, as bytes.
pub fn encode_marks(marks: &Marks) -> Result<Vec<u8>, WireError> {
    encode(Kind::Marks, |w| counts::write_marks(w, marks))
}

/// A host's task marks, from bytes. Load them with `Marks::load`.
pub fn decode_marks(bytes: &[u8]) -> Result<Marks, WireError> {
    decode(bytes, Kind::Marks, counts::read_marks)
}

/// What a record knows, as bytes.
pub fn encode_known(known: &Known) -> Result<Vec<u8>, WireError> {
    encode(Kind::Known, |w| known::write_known(w, known))
}

/// What a record knows, from bytes.
pub fn decode_known(bytes: &[u8]) -> Result<Known, WireError> {
    decode(bytes, Kind::Known, known::read_known)
}

/// A lone value, as bytes.
pub fn encode_value(value: &Value) -> Result<Vec<u8>, WireError> {
    encode(Kind::Value, |w| value::write(w, value))
}

/// A lone value, from bytes.
pub fn decode_value(bytes: &[u8]) -> Result<Value, WireError> {
    decode(bytes, Kind::Value, value::read)
}

/// A host's tally of the person's tracks, as bytes.
pub fn encode_tally(tally: &Tally) -> Result<Vec<u8>, WireError> {
    encode(Kind::Tally, |w| tally::write_tally(w, tally))
}

/// A host's tally of the person's tracks, from bytes.
pub fn decode_tally(bytes: &[u8]) -> Result<Tally, WireError> {
    decode(bytes, Kind::Tally, tally::read_tally)
}
