//! The machine's writes that make, set and drop objects by command, as the
//! engine's command buffer, revision 1: one buffer for the writes of one
//! `scene` effect into one artboard instance, which the engine checks and
//! applies whole or not at all.
//!
//! The bytes are written here, so no engine type is in the driver. Every
//! number is little endian. A buffer is a 24-byte header (`NXCB`, the
//! revision, two zero bytes, the whole length, the schema digest) and one
//! record per command, each a multiple of four bytes: its tag, two zero
//! bytes and its length, then its fields. An object is a 12-byte reference
//! (its kind, 0 none, 1 an object the file loaded by its local id, 2 one
//! made by command by its id; then the value).

use crate::Uncarried;

/// The command buffer's revision this driver writes.
pub const REVISION: u16 = 1;

/// The digest of the engine schema the buffer's type and property keys are
/// read against: the engine refuses a buffer written for another. Held
/// equal to the engine's, at the runtime this checkout builds, by
/// `nux-scene-driver`'s tests.
pub const SCHEMA_DIGEST: u64 = 0x618c_1985_2809_8166;

const MAGIC: [u8; 4] = *b"NXCB";
const TAG_CREATE: u16 = 1;
const TAG_SET: u16 = 2;
const TAG_DROP: u16 = 3;
const TAG_MOVE: u16 = 4;
const TAG_PLAY: u16 = 5;
const TAG_END: u16 = 6;
const TAG_PLAY_FOLLOW: u16 = 7;
const TAG_BIND_SOURCE: u16 = 8;
const TAG_BIND: u16 = 9;
const TAG_INPUT: u16 = 10;
const TAG_FIRE: u16 = 11;
const TAG_SLEEP: u16 = 12;
const TAG_BEGIN_FLIGHTS: u16 = 13;
const TAG_END_FLIGHTS: u16 = 14;

/// An object a command names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    /// One the scene file holds, by its local id.
    Loaded(u32),
    /// One made by command, by its id.
    Id(u64),
}

/// A value a `Set` writes.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    /// 0xAARRGGBB.
    Color(u32),
    Text(String),
    Bytes(Vec<u8>),
    Object(Reference),
    /// A file asset, by name.
    Asset(String),
}

/// One in-place flight begun by [`Command::BeginFlights`] on a command-built
/// empty surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceFlight {
    /// Command-created `LiveFlight` (62003) whose controls drive this flight.
    pub record: Reference,
    /// Lifted copy (`from` or `to`).
    pub element: Reference,
    /// Outgoing endpoint.
    pub from: Reference,
    /// Incoming endpoint.
    pub to: Reference,
    /// Upper row's copy (paint-order anchor on the root artboard).
    pub anchor: Reference,
    /// Outgoing row root box whose own crossfade opacity is excluded when
    /// computing `from`'s ancestor opacity, or `None`.
    pub from_row_root: Option<Reference>,
    /// Incoming row root box whose own crossfade opacity is excluded when
    /// computing `to`'s ancestor opacity, or `None`.
    pub to_row_root: Option<Reference>,
}

/// One command of a buffer.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Make an object of `kind` (a type key) under `parent` (or parentless for
    /// a command-made motion definition), right after `after`, or first.
    Create {
        id: u64,
        kind: u16,
        parent: Option<Reference>,
        after: Option<Reference>,
    },
    /// Write `value` to the property `property` of `object`.
    Set {
        object: Reference,
        property: u16,
        value: Value,
    },
    /// Drop `element` and everything made under it, optionally playing an exit
    /// animation (`definition` with its target slots) until the exit finishes.
    Drop {
        element: Reference,
        exit: Option<(Reference, Vec<Option<Reference>>)>,
    },
    /// Move the layout box `id` (and everything under it) under `parent`,
    /// right after `after`, or first when `after` is none.
    Move {
        id: Reference,
        parent: Reference,
        after: Option<Reference>,
    },
    /// Start a motion `motion` playing `definition` on `targets` (a slot left
    /// `None` may be bound later with `Bind`).
    Play {
        motion: u64,
        definition: Reference,
        targets: Vec<Option<Reference>>,
    },
    /// Start a follow motion `motion` playing `definition` on `targets`
    /// following `source` (or none to start unconnected at progress 0).
    PlayFollow {
        motion: u64,
        definition: Reference,
        targets: Vec<Option<Reference>>,
        source: Option<Reference>,
    },
    /// Fill target slot `slot` of a live motion `motion` with `object`.
    Bind {
        motion: u64,
        slot: u32,
        object: Reference,
    },
    /// Rebind a live follow motion `motion` to `source` (or none to unbind).
    BindSource {
        motion: u64,
        source: Option<Reference>,
    },
    /// Write `value` to input `input` of a live animator motion `motion`.
    Input {
        motion: u64,
        input: u64,
        value: Value,
    },
    /// Fire trigger `input` of a live animator motion `motion`.
    Fire { motion: u64, input: u64 },
    /// Stop a live motion `motion`.
    End { motion: u64 },
    /// Put layout boxes and/or playing motions to sleep (`asleep: true`) or
    /// wake them (`asleep: false`).
    Sleep { ids: Vec<Reference>, asleep: bool },
    /// Begin (or interrupt and redirect) in-place flights directly on a
    /// command-built page-list-less root artboard.
    BeginFlights { flights: Vec<SurfaceFlight> },
    /// Land all active in-place flights on a command-built root artboard.
    EndFlights,
}

/// The buffer for `commands`. A text, bytes or asset name longer than a
/// record holds is [`Uncarried::TooLong`].
pub fn encode(commands: &[Command]) -> Result<Vec<u8>, Uncarried> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&REVISION.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    // The whole length, written once the records are.
    out.extend_from_slice(&0u64.to_le_bytes());
    out.extend_from_slice(&SCHEMA_DIGEST.to_le_bytes());
    for command in commands {
        let start = out.len();
        match command {
            Command::Create {
                id,
                kind,
                parent,
                after,
            } => {
                record(&mut out, TAG_CREATE);
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&kind.to_le_bytes());
                out.extend_from_slice(&[0, 0]);
                reference(&mut out, *parent);
                reference(&mut out, *after);
            }
            Command::Set {
                object,
                property,
                value,
            } => {
                record(&mut out, TAG_SET);
                reference(&mut out, Some(*object));
                out.extend_from_slice(&property.to_le_bytes());
                out.extend_from_slice(&[value_kind(value), 0]);
                encode_value(&mut out, value)?;
            }
            Command::Drop { element, exit } => {
                record(&mut out, TAG_DROP);
                reference(&mut out, Some(*element));
                if let Some((definition, targets)) = exit {
                    reference(&mut out, Some(*definition));
                    let count = u32::try_from(targets.len()).map_err(|_| Uncarried::TooLong)?;
                    out.extend_from_slice(&count.to_le_bytes());
                    for target in targets {
                        reference(&mut out, *target);
                    }
                }
            }
            Command::Move { id, parent, after } => {
                record(&mut out, TAG_MOVE);
                reference(&mut out, Some(*id));
                reference(&mut out, Some(*parent));
                reference(&mut out, *after);
            }
            Command::Play {
                motion,
                definition,
                targets,
            } => {
                record(&mut out, TAG_PLAY);
                out.extend_from_slice(&motion.to_le_bytes());
                reference(&mut out, Some(*definition));
                let count = u32::try_from(targets.len()).map_err(|_| Uncarried::TooLong)?;
                out.extend_from_slice(&count.to_le_bytes());
                for target in targets {
                    reference(&mut out, *target);
                }
            }
            Command::PlayFollow {
                motion,
                definition,
                targets,
                source,
            } => {
                record(&mut out, TAG_PLAY_FOLLOW);
                out.extend_from_slice(&motion.to_le_bytes());
                reference(&mut out, *source);
                reference(&mut out, Some(*definition));
                let count = u32::try_from(targets.len()).map_err(|_| Uncarried::TooLong)?;
                out.extend_from_slice(&count.to_le_bytes());
                for target in targets {
                    reference(&mut out, *target);
                }
            }
            Command::Bind {
                motion,
                slot,
                object,
            } => {
                record(&mut out, TAG_BIND);
                out.extend_from_slice(&motion.to_le_bytes());
                out.extend_from_slice(&slot.to_le_bytes());
                reference(&mut out, Some(*object));
            }
            Command::BindSource { motion, source } => {
                record(&mut out, TAG_BIND_SOURCE);
                out.extend_from_slice(&motion.to_le_bytes());
                reference(&mut out, *source);
            }
            Command::Input {
                motion,
                input,
                value,
            } => {
                record(&mut out, TAG_INPUT);
                out.extend_from_slice(&motion.to_le_bytes());
                out.extend_from_slice(&input.to_le_bytes());
                out.extend_from_slice(&[value_kind(value), 0, 0, 0]);
                encode_value(&mut out, value)?;
            }
            Command::Fire { motion, input } => {
                record(&mut out, TAG_FIRE);
                out.extend_from_slice(&motion.to_le_bytes());
                out.extend_from_slice(&input.to_le_bytes());
            }
            Command::End { motion } => {
                record(&mut out, TAG_END);
                out.extend_from_slice(&motion.to_le_bytes());
            }
            Command::Sleep { ids, asleep } => {
                record(&mut out, TAG_SLEEP);
                out.extend_from_slice(&u32::from(*asleep).to_le_bytes());
                let count = u32::try_from(ids.len()).map_err(|_| Uncarried::TooLong)?;
                out.extend_from_slice(&count.to_le_bytes());
                for id in ids {
                    reference(&mut out, Some(*id));
                }
            }
            Command::BeginFlights { flights } => {
                record(&mut out, TAG_BEGIN_FLIGHTS);
                let count = u32::try_from(flights.len()).map_err(|_| Uncarried::TooLong)?;
                out.extend_from_slice(&count.to_le_bytes());
                for flight in flights {
                    reference(&mut out, Some(flight.record));
                    reference(&mut out, Some(flight.element));
                    reference(&mut out, Some(flight.from));
                    reference(&mut out, Some(flight.to));
                    reference(&mut out, Some(flight.anchor));
                    reference(&mut out, flight.from_row_root);
                    reference(&mut out, flight.to_row_root);
                }
            }
            Command::EndFlights => {
                record(&mut out, TAG_END_FLIGHTS);
            }
        }
        let length =
            u32::try_from(out.len().saturating_sub(start)).map_err(|_| Uncarried::TooLong)?;
        if let Some(at) = out.get_mut(start.saturating_add(4)..start.saturating_add(8)) {
            at.copy_from_slice(&length.to_le_bytes());
        }
    }
    let total = u64::try_from(out.len()).map_err(|_| Uncarried::TooLong)?;
    if let Some(at) = out.get_mut(8..16) {
        at.copy_from_slice(&total.to_le_bytes());
    }
    Ok(out)
}

/// A record's tag, two zero bytes and a zero length, written once its
/// fields are.
fn record(out: &mut Vec<u8>, tag: u16) {
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&0u32.to_le_bytes());
}

fn reference(out: &mut Vec<u8>, object: Option<Reference>) {
    let (kind, value): (u32, u64) = match object {
        None => (0, 0),
        Some(Reference::Loaded(local_id)) => (1, u64::from(local_id)),
        Some(Reference::Id(id)) => (2, id),
    };
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

/// Its length, its bytes, and zero bytes up to the next multiple of four.
fn bytes(out: &mut Vec<u8>, value: &[u8]) -> Result<(), Uncarried> {
    let length = u32::try_from(value.len()).map_err(|_| Uncarried::TooLong)?;
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(value);
    let padding = value.len().wrapping_neg() % 4;
    out.resize(out.len().saturating_add(padding), 0);
    Ok(())
}

fn value_kind(value: &Value) -> u8 {
    match value {
        Value::Number(_) => 1,
        Value::Unsigned(_) => 2,
        Value::Bool(_) => 3,
        Value::Color(_) => 4,
        Value::Text(_) => 5,
        Value::Bytes(_) => 6,
        Value::Object(_) => 7,
        Value::Asset(_) => 8,
    }
}

fn encode_value(out: &mut Vec<u8>, value: &Value) -> Result<(), Uncarried> {
    match value {
        Value::Number(number) => out.extend_from_slice(&number.to_bits().to_le_bytes()),
        Value::Unsigned(value) | Value::Color(value) => out.extend_from_slice(&value.to_le_bytes()),
        Value::Bool(value) => out.extend_from_slice(&u32::from(*value).to_le_bytes()),
        Value::Text(text) | Value::Asset(text) => bytes(out, text.as_bytes())?,
        Value::Bytes(value) => bytes(out, value)?,
        Value::Object(object) => reference(out, Some(*object)),
    }
    Ok(())
}

/// Distinct non-empty image and video asset names extracted from an encoded
/// `NXCB` v1 command buffer in deterministic first-seen order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandBufferMediaAssets {
    /// Image or video poster asset names (`Image.assetId` on non-`Video`
    /// objects and `Video.posterAssetId` on `Video` objects).
    pub images: Vec<String>,
    /// Video asset names (`Video.assetId`, i.e., `Image.assetId` targeting a
    /// live `Video` object id).
    pub videos: Vec<String>,
}

/// Distinct non-empty image asset names referenced by `Command::Set` records
/// targeting `Image.assetId` (`crate::IMAGE_ASSET_ID_PROPERTY`, excluding
/// objects created as `Video` in the same buffer) or `Video.posterAssetId`
/// (`crate::VIDEO_POSTER_ASSET_ID_PROPERTY`) inside an encoded `NXCB` v1
/// command buffer, in deterministic first-seen order.
///
/// For multi-round command streams on a live page where `Video` objects may be
/// created in an earlier round and updated later, use
/// [`command_buffer_media_assets`] with a persistent per-page `video_ids` set
/// so later-round `Video.assetId` updates are never misclassified as images.
pub fn command_buffer_image_assets(buffer: &[u8]) -> Vec<String> {
    let mut video_ids = primer_plan::compact_map::CompactSet::new();
    command_buffer_media_assets_compact(buffer, &mut video_ids).images
}

/// Distinct non-empty video asset names referenced by `Command::Set` records
/// targeting `Video.assetId` (`crate::IMAGE_ASSET_ID_PROPERTY` on an object
/// created as `crate::VIDEO_TYPE_KEY` in the same buffer) inside an encoded
/// `NXCB` v1 command buffer, in deterministic first-seen order.
///
/// For multi-round command streams on a live page, use
/// [`command_buffer_media_assets`] with a persistent per-page `video_ids` set.
pub fn command_buffer_video_assets(buffer: &[u8]) -> Vec<String> {
    let mut video_ids = primer_plan::compact_map::CompactSet::new();
    command_buffer_media_assets_compact(buffer, &mut video_ids).videos
}

/// Extracts distinct non-empty image/poster and video asset names from an
/// encoded `NXCB` v1 command buffer in a single pass while updating `video_ids`
/// with every `TAG_CREATE` (`kind == crate::VIDEO_TYPE_KEY`) and `TAG_DROP`
/// (`Reference::Id`) record encountered.
///
/// Hosts pass a per-page `video_ids` set across rounds so later-round
/// `Command::Set` updates on `Video.assetId` (which shares property key `206`
/// with `Image.assetId`) are always classified into `videos`, never `images`.
/// Malformed or unrecognized buffers return whatever valid records precede the
/// anomaly without panicking.
trait VideoIdSet {
    fn insert_id(&mut self, id: u64);
    fn remove_id(&mut self, id: u64);
    fn contains_id(&self, id: u64) -> bool;
}

impl VideoIdSet for std::collections::BTreeSet<u64> {
    fn insert_id(&mut self, id: u64) {
        self.insert(id);
    }
    fn remove_id(&mut self, id: u64) {
        self.remove(&id);
    }
    fn contains_id(&self, id: u64) -> bool {
        self.contains(&id)
    }
}

impl VideoIdSet for primer_plan::compact_map::CompactSet<u64> {
    fn insert_id(&mut self, id: u64) {
        self.insert(id);
    }
    fn remove_id(&mut self, id: u64) {
        self.remove(&id);
    }
    fn contains_id(&self, id: u64) -> bool {
        self.contains(&id)
    }
}

pub fn command_buffer_media_assets(
    buffer: &[u8],
    video_ids: &mut std::collections::BTreeSet<u64>,
) -> CommandBufferMediaAssets {
    command_buffer_media_assets_with(buffer, video_ids)
}

/// Companion to [`command_buffer_media_assets`] backed by [`CompactSet<u64>`]
/// so internal callers share the `BTreeMap<u64, u32>` index instead of
/// monomorphizing `BTreeSet<u64>`.
pub fn command_buffer_media_assets_compact(
    buffer: &[u8],
    video_ids: &mut primer_plan::compact_map::CompactSet<u64>,
) -> CommandBufferMediaAssets {
    command_buffer_media_assets_with(buffer, video_ids)
}

fn command_buffer_media_assets_with(
    buffer: &[u8],
    video_ids: &mut dyn VideoIdSet,
) -> CommandBufferMediaAssets {
    const HEADER_LEN: usize = 24;
    const CREATE_MIN_LEN: usize = 20; // 8 record header + 8 id + 2 kind + 2 pad
    const DROP_MIN_LEN: usize = 20; // 8 record header + 12 reference
    const SET_PREFIX_LEN: usize = 28; // 8 record header + 12 reference + 2 property + 1 kind + 1 pad + 4 byte_len
    const REF_ID: u8 = 2;
    const VALUE_KIND_ASSET: u8 = 8;

    let mut out = CommandBufferMediaAssets::default();
    let Some(header) = buffer.get(..HEADER_LEN) else {
        return out;
    };
    if header.get(0..4) != Some(MAGIC.as_slice()) {
        return out;
    }
    let Some(rev_bytes) = header.get(4..6).and_then(|s| <[u8; 2]>::try_from(s).ok()) else {
        return out;
    };
    if u16::from_le_bytes(rev_bytes) != REVISION {
        return out;
    }
    let Some(total_bytes) = header.get(8..16).and_then(|s| <[u8; 8]>::try_from(s).ok()) else {
        return out;
    };
    let Ok(total) = usize::try_from(u64::from_le_bytes(total_bytes)) else {
        return out;
    };
    if total < HEADER_LEN || total > buffer.len() {
        return out;
    }

    let mut seen_images: primer_plan::compact_map::CompactSet<String> =
        primer_plan::compact_map::CompactSet::new();
    let mut seen_videos: primer_plan::compact_map::CompactSet<String> =
        primer_plan::compact_map::CompactSet::new();
    let mut offset = HEADER_LEN;
    while offset < total {
        let Some(rec_head) = buffer.get(offset..offset.saturating_add(8)) else {
            break;
        };
        let Some(tag_bytes) = rec_head.get(0..2).and_then(|s| <[u8; 2]>::try_from(s).ok()) else {
            break;
        };
        let Some(len_bytes) = rec_head.get(4..8).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
            break;
        };
        let tag = u16::from_le_bytes(tag_bytes);
        let len = u32::from_le_bytes(len_bytes) as usize;
        let Some(end) = offset.checked_add(len) else {
            break;
        };
        if len < 8 || (len & 3) != 0 || end > total {
            break;
        }
        if tag == TAG_CREATE && len >= CREATE_MIN_LEN {
            if let Some(rec) = buffer.get(offset..end) {
                let id = rec
                    .get(8..16)
                    .and_then(|s| <[u8; 8]>::try_from(s).ok())
                    .map(u64::from_le_bytes);
                let kind = rec
                    .get(16..18)
                    .and_then(|s| <[u8; 2]>::try_from(s).ok())
                    .map(u16::from_le_bytes);
                if let (Some(id), Some(kind)) = (id, kind)
                    && kind == crate::VIDEO_TYPE_KEY
                {
                    video_ids.insert_id(id);
                }
            }
        } else if tag == TAG_DROP && len >= DROP_MIN_LEN {
            if let Some(rec) = buffer.get(offset..end) {
                let ref_tag = rec.get(8).copied();
                let ref_id = rec
                    .get(12..20)
                    .and_then(|s| <[u8; 8]>::try_from(s).ok())
                    .map(u64::from_le_bytes);
                if ref_tag == Some(REF_ID)
                    && let Some(id) = ref_id
                {
                    video_ids.remove_id(id);
                }
            }
        } else if tag == TAG_SET && len >= SET_PREFIX_LEN {
            if let Some(rec) = buffer.get(offset..end) {
                let ref_tag = rec.get(8).copied();
                let ref_id = rec
                    .get(12..20)
                    .and_then(|s| <[u8; 8]>::try_from(s).ok())
                    .map(u64::from_le_bytes);
                let is_video_obj =
                    ref_tag == Some(REF_ID) && ref_id.is_some_and(|id| video_ids.contains_id(id));
                let prop = rec
                    .get(20..22)
                    .and_then(|s| <[u8; 2]>::try_from(s).ok())
                    .map(u16::from_le_bytes);
                let kind = rec.get(22).copied();
                let name_len = rec
                    .get(24..28)
                    .and_then(|s| <[u8; 4]>::try_from(s).ok())
                    .map(|b| u32::from_le_bytes(b) as usize);
                let target_is_video =
                    if prop == Some(crate::IMAGE_ASSET_ID_PROPERTY) && is_video_obj {
                        Some(true)
                    } else if prop == Some(crate::VIDEO_POSTER_ASSET_ID_PROPERTY)
                        || (prop == Some(crate::IMAGE_ASSET_ID_PROPERTY) && !is_video_obj)
                    {
                        Some(false)
                    } else {
                        None
                    };
                if let Some(is_video) = target_is_video
                    && kind == Some(VALUE_KIND_ASSET)
                    && let Some(name_len) = name_len
                    && name_len > 0
                    && let Some(name_end) = SET_PREFIX_LEN.checked_add(name_len)
                    && let Some(name_bytes) = rec.get(SET_PREFIX_LEN..name_end)
                    && let Ok(name) = core::str::from_utf8(name_bytes)
                {
                    if is_video {
                        if !seen_videos.contains(name) {
                            let owned = name.to_owned();
                            seen_videos.insert(owned.clone());
                            out.videos.push(owned);
                        }
                    } else if !seen_images.contains(name) {
                        let owned = name.to_owned();
                        seen_images.insert(owned.clone());
                        out.images.push(owned);
                    }
                }
            }
        }
        offset = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_buffer_image_assets_extracts_distinct_non_empty_image_asset_names() {
        let buf = encode(&[
            Command::Create {
                id: 1,
                kind: 409,
                parent: Some(Reference::Loaded(0)),
                after: None,
            },
            Command::Set {
                object: Reference::Id(1),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset(String::new()),
            },
            Command::Set {
                object: Reference::Id(2),
                property: 279,
                value: Value::Asset("assets/font.ttf".to_owned()),
            },
            Command::Set {
                object: Reference::Id(1),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/a.png".to_owned()),
            },
            Command::Set {
                object: Reference::Id(3),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/b.png".to_owned()),
            },
            Command::Set {
                object: Reference::Id(4),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/a.png".to_owned()),
            },
            Command::Set {
                object: Reference::Id(1),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Text("https://ignored.example/c.png".to_owned()),
            },
        ])
        .expect("encode");

        assert_eq!(
            command_buffer_image_assets(&buf),
            vec![
                "https://cdn.nuxie.io/a.png".to_owned(),
                "https://cdn.nuxie.io/b.png".to_owned()
            ]
        );
        assert!(command_buffer_image_assets(&[]).is_empty());
        assert!(command_buffer_image_assets(b"not-a-command-buffer-header-at-all").is_empty());
    }

    #[test]
    fn command_buffer_media_assets_classifies_dynamic_video_updates_across_rounds() {
        let mut video_ids = std::collections::BTreeSet::new();

        // Round 1: create Video(id=10) with empty initial src and Image(id=20).
        let round1 = encode(&[
            Command::Create {
                id: 10,
                kind: crate::VIDEO_TYPE_KEY,
                parent: Some(Reference::Loaded(0)),
                after: None,
            },
            Command::Set {
                object: Reference::Id(10),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset(String::new()),
            },
            Command::Create {
                id: 20,
                kind: 409,
                parent: Some(Reference::Loaded(0)),
                after: None,
            },
            Command::Set {
                object: Reference::Id(20),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/hero-1.png".to_owned()),
            },
        ])
        .expect("encode round1");
        let media1 = command_buffer_media_assets(&round1, &mut video_ids);
        assert_eq!(
            media1.images,
            vec!["https://cdn.nuxie.io/hero-1.png".to_owned()]
        );
        assert!(media1.videos.is_empty());
        assert!(video_ids.contains(&10));
        assert!(!video_ids.contains(&20));

        // Round 2: later-round Set without TAG_CREATE swaps Video.assetId and poster, plus Image.assetId.
        let round2 = encode(&[
            Command::Set {
                object: Reference::Id(10),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/intro-2.mp4".to_owned()),
            },
            Command::Set {
                object: Reference::Id(10),
                property: crate::VIDEO_POSTER_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/poster-2.jpg".to_owned()),
            },
            Command::Set {
                object: Reference::Id(20),
                property: crate::IMAGE_ASSET_ID_PROPERTY,
                value: Value::Asset("https://cdn.nuxie.io/hero-2.png".to_owned()),
            },
        ])
        .expect("encode round2");
        let media2 = command_buffer_media_assets(&round2, &mut video_ids);
        assert_eq!(
            media2.videos,
            vec!["https://cdn.nuxie.io/intro-2.mp4".to_owned()],
            "later-round Video.assetId must classify as video"
        );
        assert_eq!(
            media2.images,
            vec![
                "https://cdn.nuxie.io/poster-2.jpg".to_owned(),
                "https://cdn.nuxie.io/hero-2.png".to_owned(),
            ],
            "Video.assetId must never leak into images; poster and Image.assetId classify as images"
        );

        // Round 3: dropping Video(id=10) removes it from tracked video_ids.
        let round3 = encode(&[Command::Drop {
            element: Reference::Id(10),
            exit: None,
        }])
        .expect("encode round3");
        let media3 = command_buffer_media_assets(&round3, &mut video_ids);
        assert!(media3.images.is_empty());
        assert!(media3.videos.is_empty());
        assert!(!video_ids.contains(&10));
    }
}
