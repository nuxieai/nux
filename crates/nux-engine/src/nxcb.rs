//! Zero-allocation streaming decoder and builder for the `NXCB` binary command
//! buffer format (revision 1).
//!
//! Matches `nux_runtime::page_player::command_buffer` wire layout, schema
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

/// FNV-1a 64-bit digest of `nux_schema::generated::DEFINITIONS`.
///
/// Precomputed so `nux-engine` does not depend on `nux-schema` at runtime;
/// verified against `nux_schema::generated::DEFINITIONS` in unit tests.
pub const SCHEMA_DIGEST: u64 = 0x618c_1985_2809_8166;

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
    /// Stable refusal code matching `nux_runtime::page_player::command_buffer`.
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
    error: Option<DecodeError>,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], at: usize, command: Option<usize>) -> Self {
        Self {
            bytes,
            at,
            command,
            error: None,
        }
    }

    #[cold]
    #[inline(never)]
    fn set_err(&mut self, offset: usize, problem: DecodeProblem) {
        self.error = Some(DecodeError {
            offset,
            command: self.command,
            problem,
        });
    }

    #[cold]
    #[inline(never)]
    fn fail_record_length(&mut self, offset: usize, declared: u32, expected: u64) {
        self.set_err(offset, DecodeProblem::RecordLength { declared, expected });
    }

    #[cold]
    #[inline(never)]
    fn take_error(self) -> DecodeError {
        self.error.unwrap_or(DecodeError {
            offset: self.at,
            command: self.command,
            problem: DecodeProblem::Truncated,
        })
    }

    fn expect_size(
        &mut self,
        size: usize,
        expected: usize,
        length_at: usize,
        declared: u32,
    ) -> Result<(), ()> {
        if size == expected {
            Ok(())
        } else {
            self.fail_record_length(length_at, declared, expected as u64);
            Err(())
        }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], ()> {
        let Some(end) = self.at.checked_add(N) else {
            self.set_err(self.at, DecodeProblem::Truncated);
            return Err(());
        };
        let Some(slice) = self.bytes.get(self.at..end) else {
            self.set_err(self.at, DecodeProblem::Truncated);
            return Err(());
        };
        let Ok(arr) = <[u8; N]>::try_from(slice) else {
            self.set_err(self.at, DecodeProblem::Truncated);
            return Err(());
        };
        self.at = end;
        Ok(arr)
    }

    fn u8(&mut self) -> Result<u8, ()> {
        Ok(self.take::<1>()?[0])
    }

    fn u16(&mut self) -> Result<u16, ()> {
        self.take().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, ()> {
        self.take().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, ()> {
        self.take().map(u64::from_le_bytes)
    }

    fn reserved_u8(&mut self) -> Result<(), ()> {
        let at = self.at;
        match self.u8()? {
            0 => Ok(()),
            _ => {
                self.set_err(at, DecodeProblem::ReservedNotZero);
                Err(())
            }
        }
    }

    fn reserved_u16(&mut self) -> Result<(), ()> {
        let at = self.at;
        match self.u16()? {
            0 => Ok(()),
            _ => {
                self.set_err(at, DecodeProblem::ReservedNotZero);
                Err(())
            }
        }
    }

    fn reference(&mut self, optional: bool) -> Result<Option<ObjectRef>, ()> {
        let at = self.at;
        let kind = self.u32()?;
        let value_at = self.at;
        let value = self.u64()?;
        match kind {
            REFERENCE_NONE if !optional => {
                self.set_err(at, DecodeProblem::MissingReference);
                Err(())
            }
            REFERENCE_NONE if value != 0 => {
                self.set_err(value_at, DecodeProblem::ReservedNotZero);
                Err(())
            }
            REFERENCE_NONE => Ok(None),
            REFERENCE_LOADED => match u32::try_from(value) {
                Ok(index) => Ok(Some(ObjectRef::Loaded(index))),
                Err(_) => {
                    self.set_err(value_at, DecodeProblem::LoadedIndexTooWide(value));
                    Err(())
                }
            },
            REFERENCE_ID => Ok(Some(ObjectRef::Id(value))),
            other => {
                self.set_err(at, DecodeProblem::UnknownReferenceKind(other));
                Err(())
            }
        }
    }

    fn object(&mut self) -> Result<ObjectRef, ()> {
        match self.reference(false)? {
            Some(obj) => Ok(obj),
            None => {
                self.set_err(self.at, DecodeProblem::MissingReference);
                Err(())
            }
        }
    }

    fn motion(
        &mut self,
        start: usize,
        length_at: usize,
        declared: u32,
    ) -> Result<(ObjectRef, TargetSlice<'a>), ()> {
        let definition = self.object()?;
        let count = self.u32()?;
        let consumed = self.at.saturating_sub(start) as u64;
        let expected =
            consumed.saturating_add((REFERENCE_LEN as u64).saturating_mul(u64::from(count)));
        if u64::from(declared) != expected {
            self.fail_record_length(length_at, declared, expected);
            return Err(());
        }
        let targets_start = self.at;
        for _ in 0..count {
            let _ = self.reference(true)?;
        }
        let Some(targets_bytes) = self.bytes.get(targets_start..self.at) else {
            self.set_err(targets_start, DecodeProblem::Truncated);
            return Err(());
        };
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
    ) -> Result<BorrowedValue<'a>, ()> {
        match kind {
            VALUE_NUMBER | VALUE_UNSIGNED | VALUE_BOOL | VALUE_COLOR => {
                self.expect_size(size, prefix_len.saturating_add(4), length_at, declared)?;
                let value_at = self.at;
                let bits = self.u32()?;
                match kind {
                    VALUE_NUMBER => Ok(BorrowedValue::Number(f32::from_bits(bits))),
                    VALUE_UNSIGNED => Ok(BorrowedValue::Unsigned(bits)),
                    VALUE_COLOR => Ok(BorrowedValue::Color(bits)),
                    _ => match bits {
                        0 => Ok(BorrowedValue::Bool(false)),
                        1 => Ok(BorrowedValue::Bool(true)),
                        other => {
                            self.set_err(value_at, DecodeProblem::BoolNotCanonical(other));
                            Err(())
                        }
                    },
                }
            }
            VALUE_ID => {
                self.expect_size(
                    size,
                    prefix_len.saturating_add(REFERENCE_LEN),
                    length_at,
                    declared,
                )?;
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
                    self.fail_record_length(length_at, declared, expected);
                    return Err(());
                }
                let content_at = self.at;
                let Some(pad_at) = content_at.checked_add(count_usize) else {
                    self.set_err(content_at, DecodeProblem::Truncated);
                    return Err(());
                };
                let Some(record_end) = start.checked_add(size) else {
                    self.set_err(start, DecodeProblem::Truncated);
                    return Err(());
                };
                let Some(content) = self.bytes.get(content_at..pad_at) else {
                    self.set_err(content_at, DecodeProblem::Truncated);
                    return Err(());
                };
                let Some(pad) = self.bytes.get(pad_at..record_end) else {
                    self.set_err(pad_at, DecodeProblem::Truncated);
                    return Err(());
                };
                if let Some(nonzero) = pad.iter().position(|byte| *byte != 0) {
                    self.set_err(pad_at.saturating_add(nonzero), DecodeProblem::PaddingNotZero);
                    return Err(());
                }
                self.at = record_end;
                if kind == VALUE_BYTES {
                    Ok(BorrowedValue::Bytes(content))
                } else {
                    let text = match std::str::from_utf8(content) {
                        Ok(text) => text,
                        Err(err) => {
                            self.set_err(
                                content_at.saturating_add(err.valid_up_to()),
                                DecodeProblem::NotUtf8,
                            );
                            return Err(());
                        }
                    };
                    if kind == VALUE_TEXT {
                        Ok(BorrowedValue::Text(text))
                    } else {
                        Ok(BorrowedValue::Asset(text))
                    }
                }
            }
            other => {
                self.set_err(kind_at, DecodeProblem::UnknownValueKind(other));
                Err(())
            }
        }
    }

    fn read_record_inner(&mut self, at: &mut usize) -> Result<CommandRecord<'a>, ()> {
        let start = *at;
        let bytes = self.bytes;
        if bytes.len().saturating_sub(start) < RECORD_HEADER_LEN {
            self.set_err(start, DecodeProblem::Truncated);
            return Err(());
        }
        let tag = self.u16()?;
        self.reserved_u16()?;
        let length = self.u32()?;
        let length_at = start.saturating_add(4);
        let size = length as usize;
        if size < RECORD_HEADER_LEN || !size.is_multiple_of(4) {
            self.set_err(length_at, DecodeProblem::BadRecordLength(length));
            return Err(());
        }
        if size > bytes.len().saturating_sub(start) {
            self.set_err(length_at, DecodeProblem::Truncated);
            return Err(());
        }
        let record_end = start.saturating_add(size);
        let Some(record_slice) = bytes.get(..record_end) else {
            self.set_err(length_at, DecodeProblem::Truncated);
            return Err(());
        };
        self.bytes = record_slice;
        let cmd = match tag {
            TAG_CREATE => {
                self.expect_size(
                    size,
                    RECORD_HEADER_LEN + 12 + 2 * REFERENCE_LEN,
                    length_at,
                    length,
                )?;
                let id = self.u64()?;
                let kind = self.u16()?;
                self.reserved_u16()?;
                let parent = self.reference(true)?;
                let after = self.reference(true)?;
                CommandRecord::Create {
                    id,
                    kind,
                    parent,
                    after,
                }
            }
            TAG_SET => {
                if size < SET_PREFIX_LEN + 4 {
                    self.fail_record_length(length_at, length, (SET_PREFIX_LEN + 4) as u64);
                    return Err(());
                }
                let object = self.object()?;
                let property = self.u16()?;
                let kind_at = self.at;
                let kind = self.u8()?;
                self.reserved_u8()?;
                let value =
                    self.value(kind_at, kind, SET_PREFIX_LEN, start, size, length_at, length)?;
                CommandRecord::Set {
                    object,
                    property,
                    value,
                }
            }
            TAG_DROP => {
                if size != DROP_LEN && size < DROP_LEN + MOTION_LEN {
                    let expected = if size < DROP_LEN {
                        DROP_LEN
                    } else {
                        DROP_LEN + MOTION_LEN
                    };
                    self.fail_record_length(length_at, length, expected as u64);
                    return Err(());
                }
                let element = self.object()?;
                let exit = if size == DROP_LEN {
                    None
                } else {
                    Some(self.motion(start, length_at, length)?)
                };
                CommandRecord::Drop { element, exit }
            }
            TAG_MOVE => {
                self.expect_size(size, RECORD_HEADER_LEN + 3 * REFERENCE_LEN, length_at, length)?;
                let id = self.object()?;
                let parent = self.object()?;
                let after = self.reference(true)?;
                CommandRecord::Move { id, parent, after }
            }
            TAG_PLAY => {
                if size < PLAY_PREFIX_LEN + MOTION_LEN {
                    self.fail_record_length(
                        length_at,
                        length,
                        (PLAY_PREFIX_LEN + MOTION_LEN) as u64,
                    );
                    return Err(());
                }
                let motion = self.u64()?;
                let (definition, targets) = self.motion(start, length_at, length)?;
                CommandRecord::Play {
                    motion,
                    definition,
                    targets,
                }
            }
            TAG_END => {
                self.expect_size(size, END_LEN, length_at, length)?;
                CommandRecord::End {
                    motion: self.u64()?,
                }
            }
            TAG_PLAY_FOLLOW => {
                if size < PLAY_FOLLOW_PREFIX_LEN + MOTION_LEN {
                    self.fail_record_length(
                        length_at,
                        length,
                        (PLAY_FOLLOW_PREFIX_LEN + MOTION_LEN) as u64,
                    );
                    return Err(());
                }
                let motion = self.u64()?;
                let source = self.reference(true)?;
                let (definition, targets) = self.motion(start, length_at, length)?;
                CommandRecord::PlayFollow {
                    motion,
                    definition,
                    targets,
                    source,
                }
            }
            TAG_BIND_SOURCE => {
                self.expect_size(size, BIND_SOURCE_LEN, length_at, length)?;
                let motion = self.u64()?;
                let source = self.reference(true)?;
                CommandRecord::BindSource { motion, source }
            }
            TAG_BIND => {
                self.expect_size(size, BIND_LEN, length_at, length)?;
                let motion = self.u64()?;
                let slot = self.u32()?;
                let object = self.object()?;
                CommandRecord::Bind {
                    motion,
                    slot,
                    object,
                }
            }
            TAG_INPUT => {
                if size < INPUT_PREFIX_LEN + 4 {
                    self.fail_record_length(length_at, length, (INPUT_PREFIX_LEN + 4) as u64);
                    return Err(());
                }
                let motion = self.u64()?;
                let input = self.u64()?;
                let kind_at = self.at;
                let kind = self.u8()?;
                self.reserved_u8()?;
                self.reserved_u16()?;
                let value = self.value(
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
                self.expect_size(size, FIRE_LEN, length_at, length)?;
                let motion = self.u64()?;
                let input = self.u64()?;
                CommandRecord::Fire { motion, input }
            }
            TAG_SLEEP => {
                if size < SLEEP_PREFIX_LEN {
                    self.fail_record_length(length_at, length, SLEEP_PREFIX_LEN as u64);
                    return Err(());
                }
                let asleep_at = self.at;
                let asleep = match self.u32()? {
                    0 => false,
                    1 => true,
                    bits => {
                        self.set_err(asleep_at, DecodeProblem::BoolNotCanonical(bits));
                        return Err(());
                    }
                };
                let count = self.u32()?;
                let expected = (SLEEP_PREFIX_LEN as u64)
                    .saturating_add(u64::from(count).saturating_mul(REFERENCE_LEN as u64));
                if size as u64 != expected {
                    self.fail_record_length(length_at, length, expected);
                    return Err(());
                }
                let ids_start = self.at;
                for _ in 0..count {
                    let _ = self.object()?;
                }
                let Some(ids_bytes) = self.bytes.get(ids_start..self.at) else {
                    self.set_err(ids_start, DecodeProblem::Truncated);
                    return Err(());
                };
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
                    self.fail_record_length(length_at, length, BEGIN_FLIGHTS_PREFIX_LEN as u64);
                    return Err(());
                }
                let count = self.u32()?;
                let expected = (BEGIN_FLIGHTS_PREFIX_LEN as u64)
                    .saturating_add(u64::from(count).saturating_mul(SURFACE_FLIGHT_LEN as u64));
                if size as u64 != expected {
                    self.fail_record_length(length_at, length, expected);
                    return Err(());
                }
                let flights_start = self.at;
                for _ in 0..count {
                    let _ = self.object()?;
                    let _ = self.object()?;
                    let _ = self.object()?;
                    let _ = self.object()?;
                    let _ = self.object()?;
                    let _ = self.reference(true)?;
                    let _ = self.reference(true)?;
                }
                let Some(flights_bytes) = self.bytes.get(flights_start..self.at) else {
                    self.set_err(flights_start, DecodeProblem::Truncated);
                    return Err(());
                };
                CommandRecord::BeginFlights {
                    flights: SurfaceFlightSlice {
                        bytes: flights_bytes,
                        count,
                    },
                }
            }
            TAG_END_FLIGHTS => {
                self.expect_size(size, END_FLIGHTS_LEN, length_at, length)?;
                CommandRecord::EndFlights
            }
            other => {
                self.set_err(start, DecodeProblem::UnknownTag(other));
                return Err(());
            }
        };
        *at = record_end;
        Ok(cmd)
    }

    fn validate_header(&mut self) -> Result<(), ()> {
        if self.bytes.len() < HEADER_LEN {
            self.set_err(
                0,
                DecodeProblem::TooShort {
                    length: self.bytes.len(),
                },
            );
            return Err(());
        }
        if self.take::<4>()? != MAGIC {
            self.set_err(0, DecodeProblem::BadMagic);
            return Err(());
        }
        let revision = self.u16()?;
        if revision != REVISION {
            self.set_err(4, DecodeProblem::UnknownRevision(revision));
            return Err(());
        }
        self.reserved_u16()?;
        let declared = self.u64()?;
        let actual = self.bytes.len() as u64;
        if declared != actual {
            self.set_err(8, DecodeProblem::LengthMismatch { declared, actual });
            return Err(());
        }
        let digest = self.u64()?;
        if digest != SCHEMA_DIGEST {
            self.set_err(
                16,
                DecodeProblem::SchemaMismatch {
                    buffer: digest,
                    runtime: SCHEMA_DIGEST,
                },
            );
            return Err(());
        }
        Ok(())
    }
}

fn read_record<'a>(
    bytes: &'a [u8],
    at: &mut usize,
    command_index: usize,
) -> Result<CommandRecord<'a>, DecodeError> {
    let mut reader = Reader::new(bytes, *at, Some(command_index));
    match reader.read_record_inner(at) {
        Ok(cmd) => Ok(cmd),
        Err(()) => Err(reader.take_error()),
    }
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
        let mut reader = Reader::new(bytes, 0, None);
        if reader.validate_header().is_err() {
            return Err(reader.take_error());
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
    const fn compute_schema_digest(definitions: &[nux_schema::Definition]) -> u64 {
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

    #[test]
    fn schema_digest_matches_nux_schema_definitions() {
        assert_ne!(SCHEMA_DIGEST, 0);
        assert_eq!(
            SCHEMA_DIGEST,
            compute_schema_digest(nux_schema::generated::DEFINITIONS),
            "SCHEMA_DIGEST constant drifted from nux_schema::generated::DEFINITIONS"
        );
    }
}
