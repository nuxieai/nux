//! Zero-allocation streaming decoder and builder for the `NXCB` binary command
//! buffer format (revision 1).
//!
//! Matches `nuxie_runtime::page_player::command_buffer` wire layout, schema
//! digest, and refusal diagnostics (`DecodeProblem::code()` `1..=17`) byte for
//! byte, without allocating intermediate `Vec<Command>`, `String`, or
//! `Vec<Option<ObjectRef>>` per record.

use crate::id::{CommandId, ObjectRef};

pub const MAGIC: [u8; 4] = *b"NXCB";
pub const REVISION: u16 = 1;
pub const HEADER_LEN: usize = 24;
const RECORD_HEADER_LEN: usize = 8;
const REFERENCE_LEN: usize = 12;
const SET_PREFIX_LEN: usize = RECORD_HEADER_LEN + REFERENCE_LEN + 4;
const DROP_LEN: usize = RECORD_HEADER_LEN + REFERENCE_LEN;
const PLAY_PREFIX_LEN: usize = RECORD_HEADER_LEN + 8;
const MOTION_LEN: usize = REFERENCE_LEN + 4;
const END_LEN: usize = RECORD_HEADER_LEN + 8;
const PLAY_FOLLOW_PREFIX_LEN: usize = RECORD_HEADER_LEN + 8 + REFERENCE_LEN;
const BIND_SOURCE_LEN: usize = RECORD_HEADER_LEN + 8 + REFERENCE_LEN;
const BIND_LEN: usize = RECORD_HEADER_LEN + 8 + 4 + REFERENCE_LEN;
const INPUT_PREFIX_LEN: usize = RECORD_HEADER_LEN + 8 + 8 + 4;
const FIRE_LEN: usize = RECORD_HEADER_LEN + 8 + 8;
const SLEEP_PREFIX_LEN: usize = RECORD_HEADER_LEN + 4 + 4;
const BEGIN_FLIGHTS_PREFIX_LEN: usize = RECORD_HEADER_LEN + 4;
const SURFACE_FLIGHT_LEN: usize = 7 * REFERENCE_LEN;
const END_FLIGHTS_LEN: usize = RECORD_HEADER_LEN;

pub const TAG_CREATE: u16 = 1;
pub const TAG_SET: u16 = 2;
pub const TAG_DROP: u16 = 3;
pub const TAG_MOVE: u16 = 4;
pub const TAG_PLAY: u16 = 5;
pub const TAG_END: u16 = 6;
pub const TAG_PLAY_FOLLOW: u16 = 7;
pub const TAG_BIND_SOURCE: u16 = 8;
pub const TAG_BIND: u16 = 9;
pub const TAG_INPUT: u16 = 10;
pub const TAG_FIRE: u16 = 11;
pub const TAG_SLEEP: u16 = 12;
pub const TAG_BEGIN_FLIGHTS: u16 = 13;
pub const TAG_END_FLIGHTS: u16 = 14;

pub const REFERENCE_NONE: u32 = 0;
pub const REFERENCE_LOADED: u32 = 1;
pub const REFERENCE_ID: u32 = 2;

pub const VALUE_NUMBER: u8 = 1;
pub const VALUE_UNSIGNED: u8 = 2;
pub const VALUE_BOOL: u8 = 3;
pub const VALUE_COLOR: u8 = 4;
pub const VALUE_TEXT: u8 = 5;
pub const VALUE_BYTES: u8 = 6;
pub const VALUE_ID: u8 = 7;
pub const VALUE_ASSET: u8 = 8;

/// FNV-1a 64-bit digest of `nuxie_schema::generated::DEFINITIONS`.
/// Identical to `nuxie_runtime::page_player::command_buffer::SCHEMA_DIGEST`.
pub const SCHEMA_DIGEST: u64 = schema_digest(nuxie_schema::generated::DEFINITIONS);

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

const fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut at = 0;
    while at < bytes.len() {
        hash ^= bytes[at] as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
        at += 1;
    }
    hash
}

const fn fnv_text(hash: u64, text: &str) -> u64 {
    fnv(fnv(hash, text.as_bytes()), &[0])
}

#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn schema_digest(definitions: &[nuxie_schema::Definition]) -> u64 {
    let mut hash = FNV_OFFSET;
    let mut index = 0;
    while index < definitions.len() {
        let definition = &definitions[index];
        hash = fnv(hash, &definition.type_key.int.to_le_bytes());
        hash = fnv_text(hash, definition.name);
        let properties = definition.properties;
        let mut property = 0;
        while property < properties.len() {
            let entry = &properties[property];
            hash = fnv(hash, &entry.key.int.to_le_bytes());
            hash = fnv_text(hash, entry.name);
            hash = fnv_text(hash, entry.declared_type);
            hash = fnv(hash, &[entry.runtime_type as u8]);
            property += 1;
        }
        index += 1;
    }
    hash
}

/// Borrowed property or input value read directly from an `NXCB` buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BorrowedValue<'a> {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    Color(u32),
    Text(&'a str),
    Bytes(&'a [u8]),
    Id(ObjectRef),
    Asset(&'a str),
}

/// Borrowed slice of pre-validated 12-byte target references inside a motion record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetSlice<'a> {
    bytes: &'a [u8],
    count: u32,
}

impl<'a> TargetSlice<'a> {
    #[inline]
    pub const fn len(&self) -> usize {
        self.count as usize
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Iterate pre-validated target slots without allocating.
    pub fn iter(&self) -> TargetIter<'a> {
        TargetIter {
            bytes: self.bytes,
            index: 0,
            count: self.count as usize,
        }
    }
}

pub struct TargetIter<'a> {
    bytes: &'a [u8],
    index: usize,
    count: usize,
}

impl Iterator for TargetIter<'_> {
    type Item = Option<ObjectRef>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.count {
            return None;
        }
        let offset = self.index.checked_mul(REFERENCE_LEN)?;
        let kind_bytes: [u8; 4] = self
            .bytes
            .get(offset..offset.checked_add(4)?)?
            .try_into()
            .ok()?;
        let val_bytes: [u8; 8] = self
            .bytes
            .get(offset.checked_add(4)?..offset.checked_add(REFERENCE_LEN)?)?
            .try_into()
            .ok()?;
        self.index = self.index.saturating_add(1);
        let kind = u32::from_le_bytes(kind_bytes);
        let val = u64::from_le_bytes(val_bytes);
        let target = match kind {
            REFERENCE_NONE => None,
            REFERENCE_LOADED => Some(ObjectRef::Loaded(val as u32)),
            REFERENCE_ID => Some(ObjectRef::Id(val)),
            _ => None,
        };
        Some(target)
    }
}

/// Borrowed slice of pre-validated 12-byte non-optional `ObjectRef` entries (`Sleep`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectRefSlice<'a> {
    bytes: &'a [u8],
    count: u32,
}

impl<'a> ObjectRefSlice<'a> {
    #[inline]
    pub const fn len(&self) -> usize {
        self.count as usize
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter(&self) -> ObjectRefIter<'a> {
        ObjectRefIter {
            bytes: self.bytes,
            index: 0,
            count: self.count as usize,
        }
    }
}

pub struct ObjectRefIter<'a> {
    bytes: &'a [u8],
    index: usize,
    count: usize,
}

impl Iterator for ObjectRefIter<'_> {
    type Item = ObjectRef;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.count {
            return None;
        }
        let offset = self.index.checked_mul(REFERENCE_LEN)?;
        let kind_bytes: [u8; 4] = self
            .bytes
            .get(offset..offset.checked_add(4)?)?
            .try_into()
            .ok()?;
        let val_bytes: [u8; 8] = self
            .bytes
            .get(offset.checked_add(4)?..offset.checked_add(REFERENCE_LEN)?)?
            .try_into()
            .ok()?;
        self.index = self.index.saturating_add(1);
        let kind = u32::from_le_bytes(kind_bytes);
        let val = u64::from_le_bytes(val_bytes);
        match kind {
            REFERENCE_LOADED => Some(ObjectRef::Loaded(val as u32)),
            REFERENCE_ID => Some(ObjectRef::Id(val)),
            _ => None,
        }
    }
}

/// One decoded `SurfaceFlight` entry inside a `BeginFlights` record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceFlightRef {
    pub record: ObjectRef,
    pub element: ObjectRef,
    pub from: ObjectRef,
    pub to: ObjectRef,
    pub anchor: ObjectRef,
    pub from_row_root: Option<ObjectRef>,
    pub to_row_root: Option<ObjectRef>,
}

/// Borrowed slice of pre-validated 84-byte `SurfaceFlightRef` entries (`BeginFlights`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceFlightSlice<'a> {
    bytes: &'a [u8],
    count: u32,
}

impl<'a> SurfaceFlightSlice<'a> {
    #[inline]
    pub const fn len(&self) -> usize {
        self.count as usize
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn iter(&self) -> SurfaceFlightIter<'a> {
        SurfaceFlightIter {
            bytes: self.bytes,
            index: 0,
            count: self.count as usize,
        }
    }
}

pub struct SurfaceFlightIter<'a> {
    bytes: &'a [u8],
    index: usize,
    count: usize,
}

impl SurfaceFlightIter<'_> {
    fn read_ref(&self, offset: usize) -> Option<Option<ObjectRef>> {
        let kind_bytes: [u8; 4] = self
            .bytes
            .get(offset..offset.checked_add(4)?)?
            .try_into()
            .ok()?;
        let val_bytes: [u8; 8] = self
            .bytes
            .get(offset.checked_add(4)?..offset.checked_add(REFERENCE_LEN)?)?
            .try_into()
            .ok()?;
        let kind = u32::from_le_bytes(kind_bytes);
        let val = u64::from_le_bytes(val_bytes);
        match kind {
            REFERENCE_NONE => Some(None),
            REFERENCE_LOADED => Some(Some(ObjectRef::Loaded(val as u32))),
            REFERENCE_ID => Some(Some(ObjectRef::Id(val))),
            _ => None,
        }
    }
}

impl Iterator for SurfaceFlightIter<'_> {
    type Item = SurfaceFlightRef;

    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.count {
            return None;
        }
        let base = self.index.checked_mul(SURFACE_FLIGHT_LEN)?;
        let record = self.read_ref(base)??;
        let element = self.read_ref(base.checked_add(REFERENCE_LEN)?)??;
        let from = self.read_ref(base.checked_add(2 * REFERENCE_LEN)?)??;
        let to = self.read_ref(base.checked_add(3 * REFERENCE_LEN)?)??;
        let anchor = self.read_ref(base.checked_add(4 * REFERENCE_LEN)?)??;
        let from_row_root = self.read_ref(base.checked_add(5 * REFERENCE_LEN)?)?;
        let to_row_root = self.read_ref(base.checked_add(6 * REFERENCE_LEN)?)?;
        self.index = self.index.saturating_add(1);
        Some(SurfaceFlightRef {
            record,
            element,
            from,
            to,
            anchor,
            from_row_root,
            to_row_root,
        })
    }
}

/// A single decoded `NXCB` command borrowing directly from the input buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CommandRecord<'a> {
    Create {
        id: CommandId,
        kind: u16,
        parent: Option<ObjectRef>,
        after: Option<ObjectRef>,
    },
    Set {
        object: ObjectRef,
        property: u16,
        value: BorrowedValue<'a>,
    },
    Drop {
        element: ObjectRef,
        exit: Option<(ObjectRef, TargetSlice<'a>)>,
    },
    Move {
        id: ObjectRef,
        parent: ObjectRef,
        after: Option<ObjectRef>,
    },
    Play {
        motion: CommandId,
        definition: ObjectRef,
        targets: TargetSlice<'a>,
    },
    PlayFollow {
        motion: CommandId,
        definition: ObjectRef,
        targets: TargetSlice<'a>,
        source: Option<ObjectRef>,
    },
    BindSource {
        motion: CommandId,
        source: Option<ObjectRef>,
    },
    End {
        motion: CommandId,
    },
    Bind {
        motion: CommandId,
        slot: u32,
        object: ObjectRef,
    },
    Input {
        motion: CommandId,
        input: CommandId,
        value: BorrowedValue<'a>,
    },
    Fire {
        motion: CommandId,
        input: CommandId,
    },
    Sleep {
        asleep: bool,
        ids: ObjectRefSlice<'a>,
    },
    BeginFlights {
        flights: SurfaceFlightSlice<'a>,
    },
    EndFlights,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    pub offset: usize,
    pub command: Option<usize>,
    pub problem: DecodeProblem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeProblem {
    TooShort { length: usize },
    BadMagic,
    UnknownRevision(u16),
    LengthMismatch { declared: u64, actual: u64 },
    SchemaMismatch { buffer: u64, runtime: u64 },
    ReservedNotZero,
    Truncated,
    BadRecordLength(u32),
    UnknownTag(u16),
    RecordLength { declared: u32, expected: u64 },
    UnknownReferenceKind(u32),
    MissingReference,
    UnknownValueKind(u8),
    BoolNotCanonical(u32),
    NotUtf8,
    PaddingNotZero,
    LoadedIndexTooWide(u64),
}

impl DecodeProblem {
    /// Stable refusal code matching `nuxie_runtime::page_player::command_buffer`.
    pub const fn code(&self) -> u32 {
        match self {
            Self::TooShort { .. } => 1,
            Self::BadMagic => 2,
            Self::UnknownRevision(_) => 3,
            Self::LengthMismatch { .. } => 4,
            Self::SchemaMismatch { .. } => 5,
            Self::ReservedNotZero => 6,
            Self::Truncated => 7,
            Self::BadRecordLength(_) => 8,
            Self::UnknownTag(_) => 9,
            Self::RecordLength { .. } => 10,
            Self::UnknownReferenceKind(_) => 11,
            Self::MissingReference => 12,
            Self::UnknownValueKind(_) => 13,
            Self::BoolNotCanonical(_) => 14,
            Self::NotUtf8 => 15,
            Self::PaddingNotZero => 16,
            Self::LoadedIndexTooWide(_) => 17,
        }
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "byte {}", self.offset)?;
        if let Some(command) = self.command {
            write!(f, ", command {command}")?;
        }
        write!(f, ": {:?}", self.problem)
    }
}

impl std::error::Error for DecodeError {}

#[inline]
const fn padding(length: usize) -> usize {
    (4 - (length % 4)) % 4
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    command: Option<usize>,
}

impl<'a> Reader<'a> {
    fn fail(&self, offset: usize, problem: DecodeProblem) -> DecodeError {
        DecodeError {
            offset,
            command: self.command,
            problem,
        }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let end = self
            .at
            .checked_add(N)
            .ok_or_else(|| self.fail(self.at, DecodeProblem::Truncated))?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or_else(|| self.fail(self.at, DecodeProblem::Truncated))?;
        let arr: [u8; N] = slice
            .try_into()
            .map_err(|_| self.fail(self.at, DecodeProblem::Truncated))?;
        self.at = end;
        Ok(arr)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        self.take().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        self.take().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, DecodeError> {
        self.take().map(u64::from_le_bytes)
    }

    fn reserved_u8(&mut self) -> Result<(), DecodeError> {
        let at = self.at;
        match self.u8()? {
            0 => Ok(()),
            _ => Err(self.fail(at, DecodeProblem::ReservedNotZero)),
        }
    }

    fn reserved_u16(&mut self) -> Result<(), DecodeError> {
        let at = self.at;
        match self.u16()? {
            0 => Ok(()),
            _ => Err(self.fail(at, DecodeProblem::ReservedNotZero)),
        }
    }

    fn reference(&mut self, optional: bool) -> Result<Option<ObjectRef>, DecodeError> {
        let at = self.at;
        let kind = self.u32()?;
        let value_at = self.at;
        let value = self.u64()?;
        match kind {
            REFERENCE_NONE if !optional => Err(self.fail(at, DecodeProblem::MissingReference)),
            REFERENCE_NONE if value != 0 => {
                Err(self.fail(value_at, DecodeProblem::ReservedNotZero))
            }
            REFERENCE_NONE => Ok(None),
            REFERENCE_LOADED => u32::try_from(value)
                .map(|index| Some(ObjectRef::Loaded(index)))
                .map_err(|_| self.fail(value_at, DecodeProblem::LoadedIndexTooWide(value))),
            REFERENCE_ID => Ok(Some(ObjectRef::Id(value))),
            other => Err(self.fail(at, DecodeProblem::UnknownReferenceKind(other))),
        }
    }

    fn object(&mut self) -> Result<ObjectRef, DecodeError> {
        self.reference(false)?
            .ok_or_else(|| self.fail(self.at, DecodeProblem::MissingReference))
    }

    fn motion(
        &mut self,
        start: usize,
        length_at: usize,
        declared: u32,
    ) -> Result<(ObjectRef, TargetSlice<'a>), DecodeError> {
        let definition = self.object()?;
        let count = self.u32()?;
        let consumed = self.at.saturating_sub(start) as u64;
        let expected =
            consumed.saturating_add((REFERENCE_LEN as u64).saturating_mul(u64::from(count)));
        if u64::from(declared) != expected {
            return Err(self.fail(
                length_at,
                DecodeProblem::RecordLength { declared, expected },
            ));
        }
        let targets_start = self.at;
        for _ in 0..count {
            let _ = self.reference(true)?;
        }
        let targets_bytes = self
            .bytes
            .get(targets_start..self.at)
            .ok_or_else(|| self.fail(targets_start, DecodeProblem::Truncated))?;
        Ok((
            definition,
            TargetSlice {
                bytes: targets_bytes,
                count,
            },
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn value(
        &mut self,
        kind_at: usize,
        kind: u8,
        prefix_len: usize,
        start: usize,
        size: usize,
        length_at: usize,
        declared: u32,
    ) -> Result<BorrowedValue<'a>, DecodeError> {
        let expect = |reader: &Self, expected: usize| {
            if size == expected {
                Ok(())
            } else {
                Err(reader.fail(
                    length_at,
                    DecodeProblem::RecordLength {
                        declared,
                        expected: expected as u64,
                    },
                ))
            }
        };
        match kind {
            VALUE_NUMBER | VALUE_UNSIGNED | VALUE_BOOL | VALUE_COLOR => {
                expect(self, prefix_len.saturating_add(4))?;
                let value_at = self.at;
                let bits = self.u32()?;
                match kind {
                    VALUE_NUMBER => Ok(BorrowedValue::Number(f32::from_bits(bits))),
                    VALUE_UNSIGNED => Ok(BorrowedValue::Unsigned(bits)),
                    VALUE_COLOR => Ok(BorrowedValue::Color(bits)),
                    _ => match bits {
                        0 => Ok(BorrowedValue::Bool(false)),
                        1 => Ok(BorrowedValue::Bool(true)),
                        other => Err(self.fail(value_at, DecodeProblem::BoolNotCanonical(other))),
                    },
                }
            }
            VALUE_ID => {
                expect(self, prefix_len.saturating_add(REFERENCE_LEN))?;
                Ok(BorrowedValue::Id(self.object()?))
            }
            VALUE_TEXT | VALUE_BYTES | VALUE_ASSET => {
                let count = self.u32()?;
                let count_usize = count as usize;
                let expected = (prefix_len as u64)
                    .saturating_add(4)
                    .saturating_add(u64::from(count))
                    .saturating_add(padding(count_usize) as u64);
                if (size as u64) != expected {
                    return Err(self.fail(
                        length_at,
                        DecodeProblem::RecordLength { declared, expected },
                    ));
                }
                let content_at = self.at;
                let pad_at = content_at
                    .checked_add(count_usize)
                    .ok_or_else(|| self.fail(content_at, DecodeProblem::Truncated))?;
                let record_end = start
                    .checked_add(size)
                    .ok_or_else(|| self.fail(start, DecodeProblem::Truncated))?;
                let content = self
                    .bytes
                    .get(content_at..pad_at)
                    .ok_or_else(|| self.fail(content_at, DecodeProblem::Truncated))?;
                let pad = self
                    .bytes
                    .get(pad_at..record_end)
                    .ok_or_else(|| self.fail(pad_at, DecodeProblem::Truncated))?;
                if let Some(nonzero) = pad.iter().position(|byte| *byte != 0) {
                    return Err(self.fail(
                        pad_at.saturating_add(nonzero),
                        DecodeProblem::PaddingNotZero,
                    ));
                }
                self.at = record_end;
                if kind == VALUE_BYTES {
                    Ok(BorrowedValue::Bytes(content))
                } else {
                    let text = std::str::from_utf8(content).map_err(|err| {
                        self.fail(
                            content_at.saturating_add(err.valid_up_to()),
                            DecodeProblem::NotUtf8,
                        )
                    })?;
                    if kind == VALUE_TEXT {
                        Ok(BorrowedValue::Text(text))
                    } else {
                        Ok(BorrowedValue::Asset(text))
                    }
                }
            }
            other => Err(self.fail(kind_at, DecodeProblem::UnknownValueKind(other))),
        }
    }
}

fn read_record<'a>(
    bytes: &'a [u8],
    at: &mut usize,
    command_index: usize,
) -> Result<CommandRecord<'a>, DecodeError> {
    let start = *at;
    let mut reader = Reader {
        bytes,
        at: start,
        command: Some(command_index),
    };
    if bytes.len().saturating_sub(start) < RECORD_HEADER_LEN {
        return Err(reader.fail(start, DecodeProblem::Truncated));
    }
    let tag = reader.u16()?;
    reader.reserved_u16()?;
    let length = reader.u32()?;
    let length_at = start.saturating_add(4);
    let size = length as usize;
    if size < RECORD_HEADER_LEN || size % 4 != 0 {
        return Err(reader.fail(length_at, DecodeProblem::BadRecordLength(length)));
    }
    if size > bytes.len().saturating_sub(start) {
        return Err(reader.fail(length_at, DecodeProblem::Truncated));
    }
    let wrong_length = |r: &Reader<'_>, expected: usize| {
        r.fail(
            length_at,
            DecodeProblem::RecordLength {
                declared: length,
                expected: expected as u64,
            },
        )
    };
    let expect = |r: &Reader<'_>, expected: usize| {
        if size == expected {
            Ok(())
        } else {
            Err(wrong_length(r, expected))
        }
    };
    let record_end = start.saturating_add(size);
    let record_slice = bytes
        .get(..record_end)
        .ok_or_else(|| reader.fail(length_at, DecodeProblem::Truncated))?;
    let mut record = Reader {
        bytes: record_slice,
        at: reader.at,
        command: Some(command_index),
    };
    let cmd = match tag {
        TAG_CREATE => {
            expect(&reader, RECORD_HEADER_LEN + 12 + 2 * REFERENCE_LEN)?;
            let id = record.u64()?;
            let kind = record.u16()?;
            record.reserved_u16()?;
            let parent = record.reference(true)?;
            let after = record.reference(true)?;
            CommandRecord::Create {
                id,
                kind,
                parent,
                after,
            }
        }
        TAG_SET => {
            if size < SET_PREFIX_LEN + 4 {
                return Err(wrong_length(&reader, SET_PREFIX_LEN + 4));
            }
            let object = record.object()?;
            let property = record.u16()?;
            let kind_at = record.at;
            let kind = record.u8()?;
            record.reserved_u8()?;
            let value = record.value(
                kind_at,
                kind,
                SET_PREFIX_LEN,
                start,
                size,
                length_at,
                length,
            )?;
            CommandRecord::Set {
                object,
                property,
                value,
            }
        }
        TAG_DROP => {
            if size != DROP_LEN && size < DROP_LEN + MOTION_LEN {
                return Err(wrong_length(
                    &reader,
                    if size < DROP_LEN {
                        DROP_LEN
                    } else {
                        DROP_LEN + MOTION_LEN
                    },
                ));
            }
            let element = record.object()?;
            let exit = if size == DROP_LEN {
                None
            } else {
                Some(record.motion(start, length_at, length)?)
            };
            CommandRecord::Drop { element, exit }
        }
        TAG_MOVE => {
            expect(&reader, RECORD_HEADER_LEN + 3 * REFERENCE_LEN)?;
            let id = record.object()?;
            let parent = record.object()?;
            let after = record.reference(true)?;
            CommandRecord::Move { id, parent, after }
        }
        TAG_PLAY => {
            if size < PLAY_PREFIX_LEN + MOTION_LEN {
                return Err(wrong_length(&reader, PLAY_PREFIX_LEN + MOTION_LEN));
            }
            let motion = record.u64()?;
            let (definition, targets) = record.motion(start, length_at, length)?;
            CommandRecord::Play {
                motion,
                definition,
                targets,
            }
        }
        TAG_END => {
            expect(&reader, END_LEN)?;
            CommandRecord::End {
                motion: record.u64()?,
            }
        }
        TAG_PLAY_FOLLOW => {
            if size < PLAY_FOLLOW_PREFIX_LEN + MOTION_LEN {
                return Err(wrong_length(&reader, PLAY_FOLLOW_PREFIX_LEN + MOTION_LEN));
            }
            let motion = record.u64()?;
            let source = record.reference(true)?;
            let (definition, targets) = record.motion(start, length_at, length)?;
            CommandRecord::PlayFollow {
                motion,
                definition,
                targets,
                source,
            }
        }
        TAG_BIND_SOURCE => {
            expect(&reader, BIND_SOURCE_LEN)?;
            let motion = record.u64()?;
            let source = record.reference(true)?;
            CommandRecord::BindSource { motion, source }
        }
        TAG_BIND => {
            expect(&reader, BIND_LEN)?;
            let motion = record.u64()?;
            let slot = record.u32()?;
            let object = record.object()?;
            CommandRecord::Bind {
                motion,
                slot,
                object,
            }
        }
        TAG_INPUT => {
            if size < INPUT_PREFIX_LEN + 4 {
                return Err(wrong_length(&reader, INPUT_PREFIX_LEN + 4));
            }
            let motion = record.u64()?;
            let input = record.u64()?;
            let kind_at = record.at;
            let kind = record.u8()?;
            record.reserved_u8()?;
            record.reserved_u16()?;
            let value = record.value(
                kind_at,
                kind,
                INPUT_PREFIX_LEN,
                start,
                size,
                length_at,
                length,
            )?;
            CommandRecord::Input {
                motion,
                input,
                value,
            }
        }
        TAG_FIRE => {
            expect(&reader, FIRE_LEN)?;
            let motion = record.u64()?;
            let input = record.u64()?;
            CommandRecord::Fire { motion, input }
        }
        TAG_SLEEP => {
            if size < SLEEP_PREFIX_LEN {
                return Err(wrong_length(&reader, SLEEP_PREFIX_LEN));
            }
            let asleep_at = record.at;
            let asleep = match record.u32()? {
                0 => false,
                1 => true,
                bits => return Err(record.fail(asleep_at, DecodeProblem::BoolNotCanonical(bits))),
            };
            let count = record.u32()?;
            let expected = (SLEEP_PREFIX_LEN as u64)
                .checked_add(u64::from(count).saturating_mul(REFERENCE_LEN as u64))
                .unwrap_or(u64::MAX);
            if size as u64 != expected {
                return Err(record.fail(
                    length_at,
                    DecodeProblem::RecordLength {
                        declared: length,
                        expected,
                    },
                ));
            }
            let ids_start = record.at;
            for _ in 0..count {
                let _ = record.object()?;
            }
            let ids_bytes = record
                .bytes
                .get(ids_start..record.at)
                .ok_or_else(|| record.fail(ids_start, DecodeProblem::Truncated))?;
            CommandRecord::Sleep {
                asleep,
                ids: ObjectRefSlice {
                    bytes: ids_bytes,
                    count,
                },
            }
        }
        TAG_BEGIN_FLIGHTS => {
            if size < BEGIN_FLIGHTS_PREFIX_LEN {
                return Err(wrong_length(&reader, BEGIN_FLIGHTS_PREFIX_LEN));
            }
            let count = record.u32()?;
            let expected = (BEGIN_FLIGHTS_PREFIX_LEN as u64)
                .checked_add(u64::from(count).saturating_mul(SURFACE_FLIGHT_LEN as u64))
                .unwrap_or(u64::MAX);
            if size as u64 != expected {
                return Err(record.fail(
                    length_at,
                    DecodeProblem::RecordLength {
                        declared: length,
                        expected,
                    },
                ));
            }
            let flights_start = record.at;
            for _ in 0..count {
                let _ = record.object()?;
                let _ = record.object()?;
                let _ = record.object()?;
                let _ = record.object()?;
                let _ = record.object()?;
                let _ = record.reference(true)?;
                let _ = record.reference(true)?;
            }
            let flights_bytes = record
                .bytes
                .get(flights_start..record.at)
                .ok_or_else(|| record.fail(flights_start, DecodeProblem::Truncated))?;
            CommandRecord::BeginFlights {
                flights: SurfaceFlightSlice {
                    bytes: flights_bytes,
                    count,
                },
            }
        }
        TAG_END_FLIGHTS => {
            expect(&reader, END_FLIGHTS_LEN)?;
            CommandRecord::EndFlights
        }
        other => return Err(reader.fail(start, DecodeProblem::UnknownTag(other))),
    };
    *at = record_end;
    Ok(cmd)
}

/// A pre-validated `NXCB` buffer that streams [`CommandRecord`]s with zero heap
/// allocations.
#[derive(Clone, Copy, Debug)]
pub struct CommandStream<'a> {
    bytes: &'a [u8],
    count: usize,
}

impl<'a> CommandStream<'a> {
    /// Validate header, schema digest, and every record in `bytes` with zero
    /// heap allocations.
    pub fn validate(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        let mut reader = Reader {
            bytes,
            at: 0,
            command: None,
        };
        if bytes.len() < HEADER_LEN {
            return Err(reader.fail(
                0,
                DecodeProblem::TooShort {
                    length: bytes.len(),
                },
            ));
        }
        if reader.take::<4>()? != MAGIC {
            return Err(reader.fail(0, DecodeProblem::BadMagic));
        }
        let revision = reader.u16()?;
        if revision != REVISION {
            return Err(reader.fail(4, DecodeProblem::UnknownRevision(revision)));
        }
        reader.reserved_u16()?;
        let declared = reader.u64()?;
        let actual = bytes.len() as u64;
        if declared != actual {
            return Err(reader.fail(8, DecodeProblem::LengthMismatch { declared, actual }));
        }
        let digest = reader.u64()?;
        if digest != SCHEMA_DIGEST {
            return Err(reader.fail(
                16,
                DecodeProblem::SchemaMismatch {
                    buffer: digest,
                    runtime: SCHEMA_DIGEST,
                },
            ));
        }
        let mut at = HEADER_LEN;
        let mut count = 0usize;
        while at < bytes.len() {
            let _ = read_record(bytes, &mut at, count)?;
            count = count.saturating_add(1);
        }
        Ok(Self { bytes, count })
    }

    #[inline]
    pub const fn len(&self) -> usize {
        self.count
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Iterate `(command_index, CommandRecord)` over this pre-validated buffer.
    pub fn iter(&self) -> CommandIter<'a> {
        CommandIter {
            bytes: self.bytes,
            at: HEADER_LEN,
            index: 0,
        }
    }
}

pub struct CommandIter<'a> {
    bytes: &'a [u8],
    at: usize,
    index: usize,
}

/// Fast-path record decoder for a buffer already proven valid by
/// [`CommandStream::validate`]. Skips redundant framing/padding/error-path
/// checks while remaining 100% safe Rust.
#[inline]
fn read_record_validated<'a>(bytes: &'a [u8], at: &mut usize) -> Option<CommandRecord<'a>> {
    #[inline(always)]
    fn u16_at(b: &[u8], off: usize) -> Option<u16> {
        let s: [u8; 2] = b.get(off..off + 2)?.try_into().ok()?;
        Some(u16::from_le_bytes(s))
    }
    #[inline(always)]
    fn u32_at(b: &[u8], off: usize) -> Option<u32> {
        let s: [u8; 4] = b.get(off..off + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(s))
    }
    #[inline(always)]
    fn u64_at(b: &[u8], off: usize) -> Option<u64> {
        let s: [u8; 8] = b.get(off..off + 8)?.try_into().ok()?;
        Some(u64::from_le_bytes(s))
    }
    #[inline(always)]
    fn opt_ref_at(b: &[u8], off: usize) -> Option<Option<ObjectRef>> {
        let kind = u32_at(b, off)?;
        let val = u64_at(b, off + 4)?;
        Some(match kind {
            REFERENCE_NONE => None,
            REFERENCE_LOADED => Some(ObjectRef::Loaded(val as u32)),
            REFERENCE_ID => Some(ObjectRef::Id(val)),
            _ => return None,
        })
    }
    #[inline(always)]
    fn req_ref_at(b: &[u8], off: usize) -> Option<ObjectRef> {
        opt_ref_at(b, off)?
    }

    let start = *at;
    let tag = u16_at(bytes, start)?;
    let size = u32_at(bytes, start + 4)? as usize;
    let record_end = start.checked_add(size)?;

    let cmd = match tag {
        TAG_CREATE => {
            let id = u64_at(bytes, start + 8)?;
            let kind = u16_at(bytes, start + 16)?;
            let parent = opt_ref_at(bytes, start + 20)?;
            let after = opt_ref_at(bytes, start + 32)?;
            CommandRecord::Create {
                id,
                kind,
                parent,
                after,
            }
        }
        TAG_SET => {
            let object = req_ref_at(bytes, start + 8)?;
            let property = u16_at(bytes, start + 20)?;
            let val_kind = *bytes.get(start + 22)?;
            let voff = start + SET_PREFIX_LEN;
            let value = match val_kind {
                VALUE_NUMBER => BorrowedValue::Number(f32::from_bits(u32_at(bytes, voff)?)),
                VALUE_UNSIGNED => BorrowedValue::Unsigned(u32_at(bytes, voff)?),
                VALUE_BOOL => BorrowedValue::Bool(u32_at(bytes, voff)? != 0),
                VALUE_COLOR => BorrowedValue::Color(u32_at(bytes, voff)?),
                VALUE_ID => BorrowedValue::Id(req_ref_at(bytes, voff)?),
                VALUE_BYTES => {
                    let count = u32_at(bytes, voff)? as usize;
                    BorrowedValue::Bytes(bytes.get(voff + 4..voff + 4 + count)?)
                }
                VALUE_TEXT => {
                    let count = u32_at(bytes, voff)? as usize;
                    let raw = bytes.get(voff + 4..voff + 4 + count)?;
                    BorrowedValue::Text(std::str::from_utf8(raw).ok()?)
                }
                VALUE_ASSET => {
                    let count = u32_at(bytes, voff)? as usize;
                    let raw = bytes.get(voff + 4..voff + 4 + count)?;
                    BorrowedValue::Asset(std::str::from_utf8(raw).ok()?)
                }
                _ => return None,
            };
            CommandRecord::Set {
                object,
                property,
                value,
            }
        }
        TAG_MOVE => {
            let id = req_ref_at(bytes, start + 8)?;
            let parent = req_ref_at(bytes, start + 20)?;
            let after = opt_ref_at(bytes, start + 32)?;
            CommandRecord::Move { id, parent, after }
        }
        _ => {
            // Less frequent records reuse the canonical decoder directly.
            let mut cursor = start;
            let rec = read_record(bytes, &mut cursor, 0).ok()?;
            *at = cursor;
            return Some(rec);
        }
    };
    *at = record_end;
    Some(cmd)
}

impl<'a> Iterator for CommandIter<'a> {
    type Item = (usize, CommandRecord<'a>);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.at >= self.bytes.len() {
            return None;
        }
        let idx = self.index;
        let record = read_record_validated(self.bytes, &mut self.at)?;
        self.index = self.index.saturating_add(1);
        Some((idx, record))
    }
}

/// Ergonomic `NXCB` buffer builder for tests, benchmarks, and converters.
pub struct NxcbBuilder {
    out: Vec<u8>,
}

impl NxcbBuilder {
    pub fn new() -> Self {
        let mut out = Vec::with_capacity(256);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&REVISION.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&SCHEMA_DIGEST.to_le_bytes());
        Self { out }
    }

    pub fn create(
        &mut self,
        id: CommandId,
        kind: u16,
        parent: Option<ObjectRef>,
        after: Option<ObjectRef>,
    ) -> &mut Self {
        let start = self.begin_record(TAG_CREATE);
        self.out.extend_from_slice(&id.to_le_bytes());
        self.out.extend_from_slice(&kind.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.put_ref(parent);
        self.put_ref(after);
        self.finish_record(start);
        self
    }

    pub fn set_number(&mut self, object: ObjectRef, property: u16, value: f32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_NUMBER, 0]);
        self.out.extend_from_slice(&value.to_bits().to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_unsigned(&mut self, object: ObjectRef, property: u16, value: u32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_UNSIGNED, 0]);
        self.out.extend_from_slice(&value.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_bool(&mut self, object: ObjectRef, property: u16, value: bool) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_BOOL, 0]);
        self.out.extend_from_slice(&u32::from(value).to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_color(&mut self, object: ObjectRef, property: u16, value: u32) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_COLOR, 0]);
        self.out.extend_from_slice(&value.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_text(&mut self, object: ObjectRef, property: u16, value: &str) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_TEXT, 0]);
        self.put_bytes(value.as_bytes());
        self.finish_record(start);
        self
    }

    pub fn set_bytes(&mut self, object: ObjectRef, property: u16, value: &[u8]) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_BYTES, 0]);
        self.put_bytes(value);
        self.finish_record(start);
        self
    }

    pub fn set_id(&mut self, object: ObjectRef, property: u16, target: ObjectRef) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_ID, 0]);
        self.put_ref(Some(target));
        self.finish_record(start);
        self
    }

    pub fn set_asset(&mut self, object: ObjectRef, property: u16, name: &str) -> &mut Self {
        let start = self.begin_record(TAG_SET);
        self.put_ref(Some(object));
        self.out.extend_from_slice(&property.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_ASSET, 0]);
        self.put_bytes(name.as_bytes());
        self.finish_record(start);
        self
    }

    pub fn drop_element(&mut self, element: ObjectRef) -> &mut Self {
        let start = self.begin_record(TAG_DROP);
        self.put_ref(Some(element));
        self.finish_record(start);
        self
    }

    pub fn drop_with_exit(
        &mut self,
        element: ObjectRef,
        definition: ObjectRef,
        targets: &[Option<ObjectRef>],
    ) -> &mut Self {
        let start = self.begin_record(TAG_DROP);
        self.put_ref(Some(element));
        self.put_motion(definition, targets);
        self.finish_record(start);
        self
    }

    pub fn move_element(
        &mut self,
        id: ObjectRef,
        parent: ObjectRef,
        after: Option<ObjectRef>,
    ) -> &mut Self {
        let start = self.begin_record(TAG_MOVE);
        self.put_ref(Some(id));
        self.put_ref(Some(parent));
        self.put_ref(after);
        self.finish_record(start);
        self
    }

    pub fn play(
        &mut self,
        motion: CommandId,
        definition: ObjectRef,
        targets: &[Option<ObjectRef>],
    ) -> &mut Self {
        let start = self.begin_record(TAG_PLAY);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.put_motion(definition, targets);
        self.finish_record(start);
        self
    }

    pub fn play_follow(
        &mut self,
        motion: CommandId,
        source: Option<ObjectRef>,
        definition: ObjectRef,
        targets: &[Option<ObjectRef>],
    ) -> &mut Self {
        let start = self.begin_record(TAG_PLAY_FOLLOW);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.put_ref(source);
        self.put_motion(definition, targets);
        self.finish_record(start);
        self
    }

    pub fn bind_source(&mut self, motion: CommandId, source: Option<ObjectRef>) -> &mut Self {
        let start = self.begin_record(TAG_BIND_SOURCE);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.put_ref(source);
        self.finish_record(start);
        self
    }

    pub fn end_motion(&mut self, motion: CommandId) -> &mut Self {
        let start = self.begin_record(TAG_END);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn bind_slot(&mut self, motion: CommandId, slot: u32, object: ObjectRef) -> &mut Self {
        let start = self.begin_record(TAG_BIND);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.out.extend_from_slice(&slot.to_le_bytes());
        self.put_ref(Some(object));
        self.finish_record(start);
        self
    }

    pub fn input_bool(&mut self, motion: CommandId, input: CommandId, value: bool) -> &mut Self {
        let start = self.begin_record(TAG_INPUT);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.out.extend_from_slice(&input.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_BOOL, 0, 0, 0]);
        self.out.extend_from_slice(&u32::from(value).to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn input_number(&mut self, motion: CommandId, input: CommandId, value: f32) -> &mut Self {
        let start = self.begin_record(TAG_INPUT);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.out.extend_from_slice(&input.to_le_bytes());
        self.out.extend_from_slice(&[VALUE_NUMBER, 0, 0, 0]);
        self.out.extend_from_slice(&value.to_bits().to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn fire_trigger(&mut self, motion: CommandId, input: CommandId) -> &mut Self {
        let start = self.begin_record(TAG_FIRE);
        self.out.extend_from_slice(&motion.to_le_bytes());
        self.out.extend_from_slice(&input.to_le_bytes());
        self.finish_record(start);
        self
    }

    pub fn sleep(&mut self, asleep: bool, ids: &[ObjectRef]) -> &mut Self {
        let start = self.begin_record(TAG_SLEEP);
        self.out.extend_from_slice(&u32::from(asleep).to_le_bytes());
        self.out
            .extend_from_slice(&(ids.len() as u32).to_le_bytes());
        for &id in ids {
            self.put_ref(Some(id));
        }
        self.finish_record(start);
        self
    }

    pub fn begin_flights(&mut self, flights: &[SurfaceFlightRef]) -> &mut Self {
        let start = self.begin_record(TAG_BEGIN_FLIGHTS);
        self.out
            .extend_from_slice(&(flights.len() as u32).to_le_bytes());
        for f in flights {
            self.put_ref(Some(f.record));
            self.put_ref(Some(f.element));
            self.put_ref(Some(f.from));
            self.put_ref(Some(f.to));
            self.put_ref(Some(f.anchor));
            self.put_ref(f.from_row_root);
            self.put_ref(f.to_row_root);
        }
        self.finish_record(start);
        self
    }

    pub fn end_flights(&mut self) -> &mut Self {
        let start = self.begin_record(TAG_END_FLIGHTS);
        self.finish_record(start);
        self
    }

    fn put_motion(&mut self, definition: ObjectRef, targets: &[Option<ObjectRef>]) {
        self.put_ref(Some(definition));
        self.out
            .extend_from_slice(&(targets.len() as u32).to_le_bytes());
        for &target in targets {
            self.put_ref(target);
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        let total = self.out.len() as u64;
        if let Some(slot) = self.out.get_mut(8..16) {
            slot.copy_from_slice(&total.to_le_bytes());
        }
        self.out
    }

    fn begin_record(&mut self, tag: u16) -> usize {
        let start = self.out.len();
        self.out.extend_from_slice(&tag.to_le_bytes());
        self.out.extend_from_slice(&0u16.to_le_bytes());
        self.out.extend_from_slice(&0u32.to_le_bytes());
        start
    }

    fn finish_record(&mut self, start: usize) {
        let len = self.out.len().saturating_sub(start) as u32;
        if let Some(slot) = self
            .out
            .get_mut(start.saturating_add(4)..start.saturating_add(8))
        {
            slot.copy_from_slice(&len.to_le_bytes());
        }
    }

    fn put_ref(&mut self, object: Option<ObjectRef>) {
        let (kind, val): (u32, u64) = match object {
            None => (REFERENCE_NONE, 0),
            Some(ObjectRef::Loaded(idx)) => (REFERENCE_LOADED, u64::from(idx)),
            Some(ObjectRef::Id(id)) => (REFERENCE_ID, id),
        };
        self.out.extend_from_slice(&kind.to_le_bytes());
        self.out.extend_from_slice(&val.to_le_bytes());
    }

    fn put_bytes(&mut self, bytes: &[u8]) {
        self.out
            .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.out.extend_from_slice(bytes);
        self.out
            .resize(self.out.len().saturating_add(padding(bytes.len())), 0);
    }
}

impl Default for NxcbBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_digest_is_nonzero() {
        assert_ne!(SCHEMA_DIGEST, 0);
        println!("SCHEMA_DIGEST={SCHEMA_DIGEST:#018x}");
    }
}
