//! Compiler-free Nux recording descriptor, kept strictly beside (and never
//! inside) the shipped Experience plan bytes.
//!
//! `primer-compile` lowers a compiled recording component and its referenced
//! takes into [`NuxRecording`], which `browser-host` and `editor` can read
//! directly without depending on the compiler crate.

use core::fmt;

use crate::bytes::{FormError, Reader as PlanReader, Writer as PlanWriter, value as value_bytes};
use crate::{ComponentId, ExternId, FactId, ObjectId, Place, Plain, Plan, ReadId, ResourceId, RouteId, SceneNames, StackRouteId};

use crate::scene::SceneAsset;
use crate::take::{
    TakeAction, TakeAnswered, TakeHostRow, TakeNextTime, TakeProgram, TakeReplyParts, TakeSettings, TakeStep, TakeStepTiming, TakeSwipeDirection, TakeTyped,
};

type Reader<'a> = PlanReader<'a, RecordingError>;
type Writer = PlanWriter<RecordingError>;

/// Magic bytes prefixing an encoded [`NuxRecording`] artifact (`.nuxrec`).
pub const RECORDING_MAGIC: [u8; 4] = *b"PRMR";
/// Format version of the `.nuxrec` binary container. Kept strictly separate from
/// `PLAN_FORMAT_VERSION` because recordings never ship.
pub const RECORDING_FORMAT_VERSION: u16 = 4;

const MOST: u32 = u32::MAX;
const MAX_PLAIN_DEPTH: u8 = 32;

/// Why a compiled recording binary failed to encode or decode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordingError {
    Form(FormError),
    NotRecording,
    UnknownVersion { found: u16, known: u16 },
    OtherPlan { found: u64, plan: u64 },
    UnknownTag { table: &'static str, found: u8 },
    BadNumber { bits: u64 },
    PlainTooDeep,
}

impl fmt::Display for RecordingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RecordingError::Form(error) => write!(f, "{error}"),
            RecordingError::NotRecording => write!(f, "not a compiled recording: the magic is not PRMR"),
            RecordingError::UnknownVersion { found, known } => write!(f, "recording format version {found}; this reader reads {known}"),
            RecordingError::OtherPlan { found, plan } => write!(f, "recording written for plan {found:016x}, opened with {plan:016x}"),
            RecordingError::UnknownTag { table, found } => write!(f, "{table}: no case numbered {found}"),
            RecordingError::BadNumber { bits } => write!(f, "the bits {bits:#018x} are not a finite number"),
            RecordingError::PlainTooDeep => write!(f, "recording plain reply exceeded maximum nesting depth"),
        }
    }
}

impl std::error::Error for RecordingError {}

impl From<FormError> for RecordingError {
    fn from(error: FormError) -> Self {
        RecordingError::Form(error)
    }
}

/// One compiled Nux recording, ready for stage reading and frame export.
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecording {
    /// Source file declaring the recording component (with `.pr`).
    pub file: String,
    /// Name of the recording component.
    pub component: String,
    /// Written canvas width in whole, even points.
    pub width: u32,
    /// Written canvas height in whole, even points.
    pub height: u32,
    /// Name of the timed `keyframes` block the root element plays.
    pub keyframes: String,
    /// Total duration of `keyframes`, in milliseconds.
    pub duration_ms: f64,
    /// Start of the work area, in milliseconds (`0.0` when unwritten).
    pub work_start_ms: f64,
    /// End of the work area, in milliseconds (`duration_ms` when unwritten).
    pub work_end_ms: f64,
    /// Each `nux/recording` tag in the component's view, in source order.
    pub tags: Vec<NuxRecordingTag>,
    /// Artboard name of the standalone recording (`rec_<Component>`).
    pub artboard_name: String,
    /// Recording component row inside [`Self::artboard_plan`].
    pub artboard_component: ComponentId,
    /// Standalone encoded command-view [`Plan`] bytes for this recording alone
    /// (zero `.riv` bytes; empty when compiled without scene output).
    pub artboard_plan: Vec<u8>,
    /// Assets referenced by `artboard_plan`, in order.
    pub artboard_assets: Vec<SceneAsset>,
    /// Compiled take programs referenced by `recording-device` tags in this recording.
    pub takes: Vec<TakeProgram>,
}

impl NuxRecording {
    /// Looks up a referenced take program by name.
    pub fn take(&self, name: &str) -> Option<&TakeProgram> {
        self.takes.iter().find(|take| take.name == name)
    }

    /// Looks up a tag by its node name (authored `id` or fallback `<tag>#<index>`).
    pub fn tag_by_node(&self, node_name: &str) -> Option<&NuxRecordingTag> {
        self.tags.iter().find(|tag| tag.node_name == node_name)
    }
}

/// One `nux/recording` tag in a [`NuxRecording`].
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingTag {
    pub id: Option<String>,
    pub tag: String,
    /// Node name written on the tag's `LayoutComponent` inside the recording artboard.
    pub node_name: String,
    /// Plan object id of the tag's `LayoutComponent` node inside the recording component.
    pub object: ObjectId,
    pub attributes: Vec<NuxRecordingAttribute>,
    pub from_ms: Option<f64>,
    pub to_ms: Option<f64>,
    pub tracks: Vec<NuxRecordingTrack>,
}

impl NuxRecordingTag {
    /// Looks up an attribute value by name.
    pub fn attribute(&self, name: &str) -> Option<&NuxRecordingValue> {
        self.attributes.iter().find(|attr| attr.name == name).map(|attr| &attr.value)
    }

    /// Looks up a keyed track by attribute name.
    pub fn track(&self, attribute: &str) -> Option<&NuxRecordingTrack> {
        self.tracks.iter().find(|track| track.attribute == attribute)
    }
}

/// One resolved attribute on a [`NuxRecordingTag`].
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingAttribute {
    pub name: String,
    pub value: NuxRecordingValue,
}

/// Resolved value of a [`NuxRecordingAttribute`].
#[derive(Debug, Clone, PartialEq)]
pub enum NuxRecordingValue {
    Number(f64),
    Text(String),
    Boolean(bool),
    Choice(String),
    Id(Option<String>),
    ElementId(Option<String>),
    File(String),
    TimeMs(f64),
    Take(String),
}

/// One keyed attribute track on a [`NuxRecordingTag`].
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingTrack {
    pub attribute: String,
    pub keys: Vec<NuxRecordingKey>,
    pub held: Option<NuxRecordingHeldProgress>,
}

/// One key inside a [`NuxRecordingTrack`].
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingKey {
    pub time_ms: f64,
    pub value: NuxRecordingValue,
    pub curve: NuxRecordingCurve,
}

/// Derived segment and progress tracks for held attributes such as `target`.
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingHeldProgress {
    pub segment_keys: Vec<NuxRecordingNumberKey>,
    pub progress_keys: Vec<NuxRecordingNumberKey>,
}

/// One numeric key inside a [`NuxRecordingHeldProgress`].
#[derive(Debug, Clone, PartialEq)]
pub struct NuxRecordingNumberKey {
    pub time_ms: f64,
    pub value: f64,
    pub curve: NuxRecordingCurve,
}

/// Easing curve starting at a recording key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NuxRecordingCurve {
    Linear,
    Hold,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    SpringBounce(f32),
    SpringPhysics { stiffness: f32, damping: f32, mass: f32 },
}

/// Encodes `recording` and the Experience's `names` (for live element-id lookup)
/// bound to `plan`'s identity into a standalone `.nuxrec` binary artifact.
pub fn encode(recording: &NuxRecording, names: &SceneNames, plan: &Plan) -> Result<Vec<u8>, RecordingError> {
    let mut w = Writer::new();
    w.raw(&RECORDING_MAGIC);
    w.u16(RECORDING_FORMAT_VERSION);
    w.u64(plan.name().0);
    write_recording(&mut w, recording)?;
    w.list("scene_names", names.entries(), MOST, |w, (comp, obj, name)| {
        w.u32(comp.0);
        w.u32(obj.0);
        w.text("name", name, MOST)
    })?;
    Ok(w.finish())
}

/// Decodes a standalone `.nuxrec` binary artifact written for `plan`.
pub fn decode(bytes: &[u8], plan: &Plan) -> Result<(NuxRecording, SceneNames), RecordingError> {
    let mut r = Reader::new(bytes);
    if r.array::<4>()? != RECORDING_MAGIC {
        return Err(RecordingError::NotRecording);
    }
    let version = r.u16()?;
    if version != RECORDING_FORMAT_VERSION {
        return Err(RecordingError::UnknownVersion { found: version, known: RECORDING_FORMAT_VERSION });
    }
    let found = r.u64()?;
    if found != plan.name().0 {
        return Err(RecordingError::OtherPlan { found, plan: plan.name().0 });
    }
    let recording = read_recording(&mut r)?;
    let entries = r.list("scene_names", MOST, 12, |r| {
        let comp = ComponentId(r.u32()?);
        let obj = ObjectId(r.u32()?);
        let name = r.text("name", MOST)?;
        Ok((comp, obj, name))
    })?;
    r.finish()?;
    Ok((recording, SceneNames::from_entries(entries)))
}

fn write_f32(w: &mut Writer, v: f32) -> Result<(), RecordingError> {
    if !v.is_finite() {
        return Err(RecordingError::BadNumber { bits: u64::from(v.to_bits()) });
    }
    w.u32(v.to_bits());
    Ok(())
}

fn read_f32(r: &mut Reader<'_>) -> Result<f32, RecordingError> {
    let bits = r.u32()?;
    let v = f32::from_bits(bits);
    if !v.is_finite() {
        return Err(RecordingError::BadNumber { bits: u64::from(bits) });
    }
    Ok(v)
}

fn write_f64(w: &mut Writer, v: f64) -> Result<(), RecordingError> {
    if !v.is_finite() {
        return Err(RecordingError::BadNumber { bits: v.to_bits() });
    }
    w.float(v);
    Ok(())
}

fn read_f64(r: &mut Reader<'_>) -> Result<f64, RecordingError> {
    let v = r.float()?;
    if !v.is_finite() {
        return Err(RecordingError::BadNumber { bits: v.to_bits() });
    }
    Ok(v)
}

fn write_asset(w: &mut Writer, asset: &SceneAsset) -> Result<(), RecordingError> {
    match asset {
        SceneAsset::PlatformFont { italic } => {
            w.u8(1);
            w.flag(*italic);
        }
        SceneAsset::Font { path } => {
            w.u8(2);
            w.text("path", path, MOST)?;
        }
        SceneAsset::Picture { path, width, height } => {
            w.u8(3);
            w.text("path", path, MOST)?;
            w.u32(*width);
            w.u32(*height);
        }
        SceneAsset::Video { path, width, height } => {
            w.u8(4);
            w.text("path", path, MOST)?;
            w.u32(*width);
            w.u32(*height);
        }
        SceneAsset::Script { path } => {
            w.u8(5);
            w.text("path", path, MOST)?;
        }
        SceneAsset::Shader { path } => {
            w.u8(6);
            w.text("path", path, MOST)?;
        }
        SceneAsset::Model3d { path } => {
            w.u8(7);
            w.text("path", path, MOST)?;
        }
        SceneAsset::Audio { path } => {
            w.u8(8);
            w.text("path", path, MOST)?;
        }
    }
    Ok(())
}

fn read_asset(r: &mut Reader<'_>) -> Result<SceneAsset, RecordingError> {
    Ok(match r.u8()? {
        1 => SceneAsset::PlatformFont { italic: r.flag()? },
        2 => SceneAsset::Font { path: r.text("path", MOST)? },
        3 => SceneAsset::Picture { path: r.text("path", MOST)?, width: r.u32()?, height: r.u32()? },
        4 => SceneAsset::Video { path: r.text("path", MOST)?, width: r.u32()?, height: r.u32()? },
        5 => SceneAsset::Script { path: r.text("path", MOST)? },
        6 => SceneAsset::Shader { path: r.text("path", MOST)? },
        7 => SceneAsset::Model3d { path: r.text("path", MOST)? },
        8 => SceneAsset::Audio { path: r.text("path", MOST)? },
        found => return Err(RecordingError::UnknownTag { table: "SceneAsset", found }),
    })
}

fn write_recording(w: &mut Writer, rec: &NuxRecording) -> Result<(), RecordingError> {
    let NuxRecording {
        file,
        component,
        width,
        height,
        keyframes,
        duration_ms,
        work_start_ms,
        work_end_ms,
        tags,
        artboard_name,
        artboard_component,
        artboard_plan,
        artboard_assets,
        takes,
    } = rec;
    w.text("file", file, MOST)?;
    w.text("component", component, MOST)?;
    w.u32(*width);
    w.u32(*height);
    w.text("keyframes", keyframes, MOST)?;
    write_f64(w, *duration_ms)?;
    write_f64(w, *work_start_ms)?;
    write_f64(w, *work_end_ms)?;
    w.list("tags", tags, MOST, write_tag)?;
    w.text("artboard_name", artboard_name, MOST)?;
    w.u32(artboard_component.0);
    w.len("artboard_plan", artboard_plan.len(), MOST)?;
    w.raw(artboard_plan);
    w.list("artboard_assets", artboard_assets, MOST, write_asset)?;
    w.list("takes", takes, MOST, write_take)?;
    Ok(())
}

fn read_recording(r: &mut Reader<'_>) -> Result<NuxRecording, RecordingError> {
    let file = r.text("file", MOST)?;
    let component = r.text("component", MOST)?;
    let width = r.u32()?;
    let height = r.u32()?;
    let keyframes = r.text("keyframes", MOST)?;
    let duration_ms = read_f64(r)?;
    let work_start_ms = read_f64(r)?;
    let work_end_ms = read_f64(r)?;
    let tags = r.list("tags", MOST, 16, read_tag)?;
    let artboard_name = r.text("artboard_name", MOST)?;
    let artboard_component = ComponentId(r.u32()?);
    let artboard_plan = r.bytes("artboard_plan", MOST)?;
    let artboard_assets = r.list("artboard_assets", MOST, 2, read_asset)?;
    let takes = r.list("takes", MOST, 16, read_take)?;
    Ok(NuxRecording {
        file,
        component,
        width,
        height,
        keyframes,
        duration_ms,
        work_start_ms,
        work_end_ms,
        tags,
        artboard_name,
        artboard_component,
        artboard_plan,
        artboard_assets,
        takes,
    })
}

fn write_tag(w: &mut Writer, tag: &NuxRecordingTag) -> Result<(), RecordingError> {
    let NuxRecordingTag { id, tag: name, node_name, object, attributes, from_ms, to_ms, tracks } = tag;
    if let Some(id) = w.mark(id.as_deref()) {
        w.text("id", id, MOST)?;
    }
    w.text("tag", name, MOST)?;
    w.text("node_name", node_name, MOST)?;
    w.u32(object.0);
    w.list("attributes", attributes, MOST, |w, attr| {
        w.text("attr_name", &attr.name, MOST)?;
        write_rec_value(w, &attr.value)
    })?;
    if let Some(v) = w.mark(*from_ms) {
        write_f64(w, v)?;
    }
    if let Some(v) = w.mark(*to_ms) {
        write_f64(w, v)?;
    }
    w.list("tracks", tracks, MOST, write_track)
}

fn read_tag(r: &mut Reader<'_>) -> Result<NuxRecordingTag, RecordingError> {
    let id = r.optional(|r| r.text("id", MOST))?;
    let tag = r.text("tag", MOST)?;
    let node_name = r.text("node_name", MOST)?;
    let object = ObjectId(r.u32()?);
    let attributes = r.list("attributes", MOST, 5, |r| {
        let name = r.text("attr_name", MOST)?;
        let value = read_rec_value(r)?;
        Ok(NuxRecordingAttribute { name, value })
    })?;
    let from_ms = r.optional(read_f64)?;
    let to_ms = r.optional(read_f64)?;
    let tracks = r.list("tracks", MOST, 9, read_track)?;
    Ok(NuxRecordingTag { id, tag, node_name, object, attributes, from_ms, to_ms, tracks })
}

fn write_rec_value(w: &mut Writer, value: &NuxRecordingValue) -> Result<(), RecordingError> {
    match value {
        NuxRecordingValue::Number(v) => {
            w.u8(1);
            write_f64(w, *v)
        }
        NuxRecordingValue::Text(s) => {
            w.u8(2);
            w.text("text", s, MOST)
        }
        NuxRecordingValue::Boolean(b) => {
            w.u8(3);
            w.flag(*b);
            Ok(())
        }
        NuxRecordingValue::Choice(s) => {
            w.u8(4);
            w.text("choice", s, MOST)
        }
        NuxRecordingValue::Id(opt) => {
            w.u8(5);
            if let Some(s) = w.mark(opt.as_deref()) {
                w.text("id", s, MOST)?;
            }
            Ok(())
        }
        NuxRecordingValue::ElementId(opt) => {
            w.u8(6);
            if let Some(s) = w.mark(opt.as_deref()) {
                w.text("element_id", s, MOST)?;
            }
            Ok(())
        }
        NuxRecordingValue::File(s) => {
            w.u8(7);
            w.text("file", s, MOST)
        }
        NuxRecordingValue::TimeMs(v) => {
            w.u8(8);
            write_f64(w, *v)
        }
        NuxRecordingValue::Take(s) => {
            w.u8(9);
            w.text("take", s, MOST)
        }
    }
}

fn read_rec_value(r: &mut Reader<'_>) -> Result<NuxRecordingValue, RecordingError> {
    Ok(match r.u8()? {
        1 => NuxRecordingValue::Number(read_f64(r)?),
        2 => NuxRecordingValue::Text(r.text("text", MOST)?),
        3 => NuxRecordingValue::Boolean(r.flag()?),
        4 => NuxRecordingValue::Choice(r.text("choice", MOST)?),
        5 => NuxRecordingValue::Id(r.optional(|r| r.text("id", MOST))?),
        6 => NuxRecordingValue::ElementId(r.optional(|r| r.text("element_id", MOST))?),
        7 => NuxRecordingValue::File(r.text("file", MOST)?),
        8 => NuxRecordingValue::TimeMs(read_f64(r)?),
        9 => NuxRecordingValue::Take(r.text("take", MOST)?),
        found => return Err(RecordingError::UnknownTag { table: "NuxRecordingValue", found }),
    })
}

fn write_curve(w: &mut Writer, curve: NuxRecordingCurve) -> Result<(), RecordingError> {
    match curve {
        NuxRecordingCurve::Linear => {
            w.u8(1);
            Ok(())
        }
        NuxRecordingCurve::Hold => {
            w.u8(2);
            Ok(())
        }
        NuxRecordingCurve::Cubic { x1, y1, x2, y2 } => {
            w.u8(3);
            write_f32(w, x1)?;
            write_f32(w, y1)?;
            write_f32(w, x2)?;
            write_f32(w, y2)
        }
        NuxRecordingCurve::SpringBounce(b) => {
            w.u8(4);
            write_f32(w, b)
        }
        NuxRecordingCurve::SpringPhysics { stiffness, damping, mass } => {
            w.u8(5);
            write_f32(w, stiffness)?;
            write_f32(w, damping)?;
            write_f32(w, mass)
        }
    }
}

fn read_curve(r: &mut Reader<'_>) -> Result<NuxRecordingCurve, RecordingError> {
    Ok(match r.u8()? {
        1 => NuxRecordingCurve::Linear,
        2 => NuxRecordingCurve::Hold,
        3 => NuxRecordingCurve::Cubic { x1: read_f32(r)?, y1: read_f32(r)?, x2: read_f32(r)?, y2: read_f32(r)? },
        4 => NuxRecordingCurve::SpringBounce(read_f32(r)?),
        5 => NuxRecordingCurve::SpringPhysics { stiffness: read_f32(r)?, damping: read_f32(r)?, mass: read_f32(r)? },
        found => return Err(RecordingError::UnknownTag { table: "NuxRecordingCurve", found }),
    })
}

fn write_number_key(w: &mut Writer, key: &NuxRecordingNumberKey) -> Result<(), RecordingError> {
    write_f64(w, key.time_ms)?;
    write_f64(w, key.value)?;
    write_curve(w, key.curve)
}

fn read_number_key(r: &mut Reader<'_>) -> Result<NuxRecordingNumberKey, RecordingError> {
    Ok(NuxRecordingNumberKey { time_ms: read_f64(r)?, value: read_f64(r)?, curve: read_curve(r)? })
}

fn write_track(w: &mut Writer, track: &NuxRecordingTrack) -> Result<(), RecordingError> {
    w.text("attribute", &track.attribute, MOST)?;
    w.list("keys", &track.keys, MOST, |w, key| {
        write_f64(w, key.time_ms)?;
        write_rec_value(w, &key.value)?;
        write_curve(w, key.curve)
    })?;
    if let Some(held) = w.mark(track.held.as_ref()) {
        w.list("segment_keys", &held.segment_keys, MOST, write_number_key)?;
        w.list("progress_keys", &held.progress_keys, MOST, write_number_key)?;
    }
    Ok(())
}

fn read_track(r: &mut Reader<'_>) -> Result<NuxRecordingTrack, RecordingError> {
    let attribute = r.text("attribute", MOST)?;
    let keys = r.list("keys", MOST, 10, |r| {
        Ok(NuxRecordingKey { time_ms: read_f64(r)?, value: read_rec_value(r)?, curve: read_curve(r)? })
    })?;
    let held = r.optional(|r| {
        let segment_keys = r.list("segment_keys", MOST, 17, read_number_key)?;
        let progress_keys = r.list("progress_keys", MOST, 17, read_number_key)?;
        Ok(NuxRecordingHeldProgress { segment_keys, progress_keys })
    })?;
    Ok(NuxRecordingTrack { attribute, keys, held })
}

fn write_take(w: &mut Writer, take: &TakeProgram) -> Result<(), RecordingError> {
    let TakeProgram { name, file, times, connection, answers, settings, duration_ms, steps } = take;
    w.text("take_name", name, MOST)?;
    w.text("take_file", file, MOST)?;
    w.list("times", times, MOST, |w, item| {
        w.u32(item.row.0);
        w.u8(item.hour);
        w.u8(item.minute);
        Ok(())
    })?;
    if let Some(conn) = w.mark(*connection) {
        w.u32(conn.0);
    }
    w.list("answers", answers, MOST, |w, item| {
        write_host_row(w, item.row);
        value_bytes::write(w, &item.value)
    })?;
    write_settings(w, *settings)?;
    w.i64(*duration_ms);
    w.list("steps", steps, MOST, write_step)
}

fn read_take(r: &mut Reader<'_>) -> Result<TakeProgram, RecordingError> {
    let name = r.text("take_name", MOST)?;
    let file = r.text("take_file", MOST)?;
    let times = r.list("times", MOST, 6, |r| {
        Ok(TakeNextTime { row: ResourceId(r.u32()?), hour: r.u8()?, minute: r.u8()? })
    })?;
    let connection = r.optional(|r| Ok(ResourceId(r.u32()?)))?;
    let answers = r.list("answers", MOST, 6, |r| {
        let row = read_host_row(r)?;
        let value = value_bytes::read(r)?;
        Ok(TakeAnswered { row, value })
    })?;
    let settings = read_settings(r)?;
    let duration_ms = r.i64()?;
    let steps = r.list("steps", MOST, 16, read_step)?;
    Ok(TakeProgram { name, file, times, connection, answers, settings, duration_ms, steps })
}

fn write_host_row(w: &mut Writer, row: TakeHostRow) {
    match row {
        TakeHostRow::Fact(id) => {
            w.u8(1);
            w.u32(id.0);
        }
        TakeHostRow::Resource(id) => {
            w.u8(2);
            w.u32(id.0);
        }
        TakeHostRow::Read(id) => {
            w.u8(3);
            w.u32(id.0);
        }
    }
}

fn read_host_row(r: &mut Reader<'_>) -> Result<TakeHostRow, RecordingError> {
    Ok(match r.u8()? {
        1 => TakeHostRow::Fact(FactId(r.u32()?)),
        2 => TakeHostRow::Resource(ResourceId(r.u32()?)),
        3 => TakeHostRow::Read(ReadId(r.u32()?)),
        found => return Err(RecordingError::UnknownTag { table: "TakeHostRow", found }),
    })
}

fn write_settings(w: &mut Writer, settings: TakeSettings) -> Result<(), RecordingError> {
    let TakeSettings { size, dark, reduce_motion, text_size } = settings;
    if let Some((width, height)) = w.mark(size) {
        w.u32(width);
        w.u32(height);
    }
    if let Some(d) = w.mark(dark) {
        w.flag(d);
    }
    if let Some(rm) = w.mark(reduce_motion) {
        w.flag(rm);
    }
    if let Some(ts) = w.mark(text_size) {
        write_f64(w, ts)?;
    }
    Ok(())
}

fn read_settings(r: &mut Reader<'_>) -> Result<TakeSettings, RecordingError> {
    let size = r.optional(|r| Ok((r.u32()?, r.u32()?)))?;
    let dark = r.optional(|r| r.flag())?;
    let reduce_motion = r.optional(|r| r.flag())?;
    let text_size = r.optional(read_f64)?;
    Ok(TakeSettings { size, dark, reduce_motion, text_size })
}

fn write_timing(w: &mut Writer, timing: TakeStepTiming) -> Result<(), RecordingError> {
    let TakeStepTiming { start_ms, lead_ms, active_ms, gap_ms, after_ms, duration_ms, from } = timing;
    w.i64(start_ms);
    w.i64(lead_ms);
    w.i64(active_ms);
    w.i64(gap_ms);
    w.i64(after_ms);
    w.i64(duration_ms);
    if let Some((x, y)) = w.mark(from) {
        write_f64(w, x)?;
        write_f64(w, y)?;
    }
    Ok(())
}

fn read_timing(r: &mut Reader<'_>) -> Result<TakeStepTiming, RecordingError> {
    let start_ms = r.i64()?;
    let lead_ms = r.i64()?;
    let active_ms = r.i64()?;
    let gap_ms = r.i64()?;
    let after_ms = r.i64()?;
    let duration_ms = r.i64()?;
    let from = r.optional(|r| Ok((read_f64(r)?, read_f64(r)?)))?;
    Ok(TakeStepTiming { start_ms, lead_ms, active_ms, gap_ms, after_ms, duration_ms, from })
}

fn write_direction(w: &mut Writer, dir: TakeSwipeDirection) {
    w.u8(match dir {
        TakeSwipeDirection::Up => 1,
        TakeSwipeDirection::Down => 2,
        TakeSwipeDirection::Left => 3,
        TakeSwipeDirection::Right => 4,
    });
}

fn read_direction(r: &mut Reader<'_>) -> Result<TakeSwipeDirection, RecordingError> {
    Ok(match r.u8()? {
        1 => TakeSwipeDirection::Up,
        2 => TakeSwipeDirection::Down,
        3 => TakeSwipeDirection::Left,
        4 => TakeSwipeDirection::Right,
        found => return Err(RecordingError::UnknownTag { table: "TakeSwipeDirection", found }),
    })
}

fn write_plain(w: &mut Writer, plain: &Plain, depth: u8) -> Result<(), RecordingError> {
    if depth >= MAX_PLAIN_DEPTH {
        return Err(RecordingError::PlainTooDeep);
    }
    let next = depth.saturating_add(1);
    match plain {
        Plain::Bool(b) => {
            w.u8(1);
            w.flag(*b);
            Ok(())
        }
        Plain::Number(n) => {
            w.u8(2);
            w.number(*n);
            Ok(())
        }
        Plain::Text(s) => {
            w.u8(3);
            w.text("plain_text", s, MOST)
        }
        Plain::Duration(ms) => {
            w.u8(4);
            w.i64(*ms);
            Ok(())
        }
        Plain::Case(s) => {
            w.u8(5);
            w.text("plain_case", s, MOST)
        }
        Plain::None => {
            w.u8(6);
            Ok(())
        }
        Plain::List(items) => {
            w.u8(7);
            w.list("plain_list", items, MOST, |w, item| write_plain(w, item, next))
        }
        Plain::Fields(fields) => {
            w.u8(8);
            w.list("plain_fields", fields, MOST, |w, (k, v)| {
                w.text("field_name", k, MOST)?;
                write_plain(w, v, next)
            })
        }
    }
}

fn read_plain(r: &mut Reader<'_>, depth: u8) -> Result<Plain, RecordingError> {
    if depth >= MAX_PLAIN_DEPTH {
        return Err(RecordingError::PlainTooDeep);
    }
    let next = depth.saturating_add(1);
    Ok(match r.u8()? {
        1 => Plain::Bool(r.flag()?),
        2 => Plain::Number(r.number()?),
        3 => Plain::Text(r.text("plain_text", MOST)?),
        4 => Plain::Duration(r.i64()?),
        5 => Plain::Case(r.text("plain_case", MOST)?),
        6 => Plain::None,
        7 => Plain::List(r.list("plain_list", MOST, 1, |r| read_plain(r, next))?),
        8 => Plain::Fields(r.list("plain_fields", MOST, 5, |r| {
            let k = r.text("field_name", MOST)?;
            let v = read_plain(r, next)?;
            Ok((k, v))
        })?),
        found => return Err(RecordingError::UnknownTag { table: "Plain", found }),
    })
}

fn write_step(w: &mut Writer, step: &TakeStep) -> Result<(), RecordingError> {
    let TakeStep { index, span, timing, action } = step;
    w.u32(u32::try_from(*index).map_err(|_| FormError::TooLong { field: "step_index", length: *index as u64, most: MOST })?);
    w.u32(span.0);
    w.u32(span.1);
    write_timing(w, *timing)?;
    write_action(w, action)
}

fn read_step(r: &mut Reader<'_>) -> Result<TakeStep, RecordingError> {
    let index = usize::try_from(r.u32()?).map_err(|_| RecordingError::UnknownTag { table: "step_index", found: 0 })?;
    let line = r.u32()?;
    let col = r.u32()?;
    let timing = read_timing(r)?;
    let action = read_action(r)?;
    Ok(TakeStep { index, span: (line, col), timing, action })
}

fn write_action(w: &mut Writer, action: &TakeAction) -> Result<(), RecordingError> {
    match action {
        TakeAction::Given { row, value } => {
            w.u8(1);
            write_host_row(w, *row);
            value_bytes::write(w, value)
        }
        TakeAction::ClockTo(ms) => {
            w.u8(2);
            w.i64(*ms);
            Ok(())
        }
        TakeAction::ClockBy(ms) => {
            w.u8(3);
            w.i64(*ms);
            Ok(())
        }
        TakeAction::Event { name, side, fields } => {
            w.u8(4);
            w.text("event_name", name, MOST)?;
            w.u8(match side {
                Place::Client => 1,
                Place::Server => 2,
            });
            value_bytes::write_list(w, "event_fields", fields, MOST)
        }
        TakeAction::Wait(ms) => {
            w.u8(5);
            w.i64(*ms);
            Ok(())
        }
        TakeAction::Tap { id } => {
            w.u8(6);
            w.text("id", id, MOST)
        }
        TakeAction::TapTwice { id } => {
            w.u8(7);
            w.text("id", id, MOST)
        }
        TakeAction::Press { id } => {
            w.u8(8);
            w.text("id", id, MOST)
        }
        TakeAction::Type { id, typed } => {
            w.u8(9);
            w.text("id", id, MOST)?;
            match typed {
                TakeTyped::Text(s) => {
                    w.u8(1);
                    w.text("typed", s, MOST)
                }
                TakeTyped::Enter => {
                    w.u8(2);
                    Ok(())
                }
            }
        }
        TakeAction::Swipe => {
            w.u8(10);
            Ok(())
        }
        TakeAction::SwipeBack => {
            w.u8(11);
            Ok(())
        }
        TakeAction::SwipeElement { id, direction, share } => {
            w.u8(12);
            w.text("id", id, MOST)?;
            write_direction(w, *direction);
            write_f64(w, *share)
        }
        TakeAction::Flick { id, direction } => {
            w.u8(13);
            w.text("id", id, MOST)?;
            write_direction(w, *direction);
            Ok(())
        }
        TakeAction::Scroll { id, x, y } => {
            w.u8(14);
            w.text("id", id, MOST)?;
            write_f64(w, *x)?;
            write_f64(w, *y)
        }
        TakeAction::Drag { id, x, y } => {
            w.u8(15);
            w.text("id", id, MOST)?;
            write_f64(w, *x)?;
            write_f64(w, *y)
        }
        TakeAction::PullSheet { x, y } => {
            w.u8(16);
            write_f64(w, *x)?;
            write_f64(w, *y)
        }
        TakeAction::Back => {
            w.u8(17);
            Ok(())
        }
        TakeAction::AppCloses => {
            w.u8(18);
            Ok(())
        }
        TakeAction::AppOpens => {
            w.u8(19);
            Ok(())
        }
        TakeAction::Offline => {
            w.u8(20);
            Ok(())
        }
        TakeAction::Online => {
            w.u8(21);
            Ok(())
        }
        TakeAction::Navigate { address, refused } => {
            w.u8(22);
            w.text("address", address, MOST)?;
            w.flag(*refused);
            Ok(())
        }
        TakeAction::Reply { ext, reply } => {
            w.u8(23);
            w.u32(ext.0);
            match reply {
                TakeReplyParts::Fields(vals) => {
                    w.u8(1);
                    value_bytes::write_list(w, "reply_fields", vals, MOST)
                }
                TakeReplyParts::One(val) => {
                    w.u8(2);
                    value_bytes::write(w, val)
                }
                TakeReplyParts::Written(plain) => {
                    w.u8(3);
                    write_plain(w, plain, 0)
                }
            }
        }
        TakeAction::Fail { ext, code, reason, message } => {
            w.u8(24);
            w.u32(ext.0);
            w.u32(u32::try_from(*code).map_err(|_| FormError::TooLong { field: "fail_code", length: *code as u64, most: MOST })?);
            w.text("reason", reason, MOST)?;
            w.text("message", message, MOST)
        }
        TakeAction::Size { width, height } => {
            w.u8(25);
            w.u32(*width);
            w.u32(*height);
            Ok(())
        }
        TakeAction::Scheme { dark } => {
            w.u8(26);
            w.flag(*dark);
            Ok(())
        }
        TakeAction::Motion { reduce } => {
            w.u8(27);
            w.flag(*reduce);
            Ok(())
        }
        TakeAction::TextSize(size) => {
            w.u8(28);
            write_f64(w, *size)
        }
        TakeAction::ExpectRoute(route) => {
            w.u8(29);
            if let Some(id) = w.mark(*route) {
                w.u32(id.0);
            }
            Ok(())
        }
        TakeAction::ExpectEntry(entry) => {
            w.u8(30);
            if let Some(id) = w.mark(*entry) {
                w.u32(id.0);
            }
            Ok(())
        }
        TakeAction::ExpectEnded => {
            w.u8(31);
            Ok(())
        }
        TakeAction::ExpectHas { id } => {
            w.u8(32);
            w.text("id", id, MOST)
        }
        TakeAction::ExpectMissing { id } => {
            w.u8(33);
            w.text("id", id, MOST)
        }
        TakeAction::ExpectText { id, words } => {
            w.u8(34);
            w.text("id", id, MOST)?;
            w.text("words", words, MOST)
        }
        TakeAction::OnDevice { device } => {
            w.u8(35);
            w.u8(*device);
            Ok(())
        }
        TakeAction::ExpectMachineOnly => {
            w.u8(36);
            Ok(())
        }
        TakeAction::ScrollTo { id, target } => {
            w.u8(37);
            w.text("id", id, MOST)?;
            write_f64(w, *target)
        }
    }
}

fn read_action(r: &mut Reader<'_>) -> Result<TakeAction, RecordingError> {
    Ok(match r.u8()? {
        1 => TakeAction::Given { row: read_host_row(r)?, value: value_bytes::read(r)? },
        2 => TakeAction::ClockTo(r.i64()?),
        3 => TakeAction::ClockBy(r.i64()?),
        4 => {
            let name = r.text("event_name", MOST)?;
            let side = match r.u8()? {
                1 => Place::Client,
                2 => Place::Server,
                found => return Err(RecordingError::UnknownTag { table: "Place", found }),
            };
            let fields = value_bytes::read_list(r, "event_fields", MOST)?;
            TakeAction::Event { name, side, fields }
        }
        5 => TakeAction::Wait(r.i64()?),
        6 => TakeAction::Tap { id: r.text("id", MOST)? },
        7 => TakeAction::TapTwice { id: r.text("id", MOST)? },
        8 => TakeAction::Press { id: r.text("id", MOST)? },
        9 => {
            let id = r.text("id", MOST)?;
            let typed = match r.u8()? {
                1 => TakeTyped::Text(r.text("typed", MOST)?),
                2 => TakeTyped::Enter,
                found => return Err(RecordingError::UnknownTag { table: "TakeTyped", found }),
            };
            TakeAction::Type { id, typed }
        }
        10 => TakeAction::Swipe,
        11 => TakeAction::SwipeBack,
        12 => TakeAction::SwipeElement { id: r.text("id", MOST)?, direction: read_direction(r)?, share: read_f64(r)? },
        13 => TakeAction::Flick { id: r.text("id", MOST)?, direction: read_direction(r)? },
        14 => TakeAction::Scroll { id: r.text("id", MOST)?, x: read_f64(r)?, y: read_f64(r)? },
        15 => TakeAction::Drag { id: r.text("id", MOST)?, x: read_f64(r)?, y: read_f64(r)? },
        16 => TakeAction::PullSheet { x: read_f64(r)?, y: read_f64(r)? },
        17 => TakeAction::Back,
        18 => TakeAction::AppCloses,
        19 => TakeAction::AppOpens,
        20 => TakeAction::Offline,
        21 => TakeAction::Online,
        22 => TakeAction::Navigate { address: r.text("address", MOST)?, refused: r.flag()? },
        23 => {
            let ext = ExternId(r.u32()?);
            let reply = match r.u8()? {
                1 => TakeReplyParts::Fields(value_bytes::read_list(r, "reply_fields", MOST)?),
                2 => TakeReplyParts::One(value_bytes::read(r)?),
                3 => TakeReplyParts::Written(read_plain(r, 0)?),
                found => return Err(RecordingError::UnknownTag { table: "TakeReplyParts", found }),
            };
            TakeAction::Reply { ext, reply }
        }
        24 => {
            let ext = ExternId(r.u32()?);
            let code = usize::try_from(r.u32()?).map_err(|_| RecordingError::UnknownTag { table: "fail_code", found: 0 })?;
            let reason = r.text("reason", MOST)?;
            let message = r.text("message", MOST)?;
            TakeAction::Fail { ext, code, reason, message }
        }
        25 => TakeAction::Size { width: r.u32()?, height: r.u32()? },
        26 => TakeAction::Scheme { dark: r.flag()? },
        27 => TakeAction::Motion { reduce: r.flag()? },
        28 => TakeAction::TextSize(read_f64(r)?),
        29 => TakeAction::ExpectRoute(r.optional(|r| Ok(RouteId(r.u32()?)))?),
        30 => TakeAction::ExpectEntry(r.optional(|r| Ok(StackRouteId(r.u32()?)))?),
        31 => TakeAction::ExpectEnded,
        32 => TakeAction::ExpectHas { id: r.text("id", MOST)? },
        33 => TakeAction::ExpectMissing { id: r.text("id", MOST)? },
        34 => TakeAction::ExpectText { id: r.text("id", MOST)?, words: r.text("words", MOST)? },
        35 => TakeAction::OnDevice { device: r.u8()? },
        36 => TakeAction::ExpectMachineOnly,
        37 => TakeAction::ScrollTo { id: r.text("id", MOST)?, target: read_f64(r)? },
        found => return Err(RecordingError::UnknownTag { table: "TakeAction", found }),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    use super::*;
    use crate::{Builder, Number, Provides, Value};

    fn minimal_plan(experience: &str) -> Plan {
        let b = Builder::new("app", experience, 1);
        Plan::load(b.finish(), &Provides::nothing()).expect("minimal plan")
    }

    #[test]
    fn recording_round_trips_through_nuxrec_bytes() {
        let plan = minimal_plan("rec-codec");
        let rec = NuxRecording {
            file: "recordings/launch.pr".to_owned(),
            component: "Launch".to_owned(),
            width: 360,
            height: 640,
            keyframes: "timeline".to_owned(),
            duration_ms: 4_000.0,
            work_start_ms: 500.0,
            work_end_ms: 3_500.0,
            tags: vec![NuxRecordingTag {
                id: Some("phone".to_owned()),
                tag: "recording-device".to_owned(),
                node_name: "phone".to_owned(),
                object: ObjectId(3),
                attributes: vec![
                    NuxRecordingAttribute { name: "take".to_owned(), value: NuxRecordingValue::Take("demo".to_owned()) },
                    NuxRecordingAttribute { name: "look".to_owned(), value: NuxRecordingValue::Choice("none".to_owned()) },
                ],
                from_ms: Some(0.0),
                to_ms: Some(4_000.0),
                tracks: vec![NuxRecordingTrack {
                    attribute: "time".to_owned(),
                    keys: vec![
                        NuxRecordingKey { time_ms: 0.0, value: NuxRecordingValue::TimeMs(0.0), curve: NuxRecordingCurve::Linear },
                        NuxRecordingKey {
                            time_ms: 4_000.0,
                            value: NuxRecordingValue::TimeMs(4_000.0),
                            curve: NuxRecordingCurve::SpringPhysics { stiffness: 200.0, damping: 24.0, mass: 1.0 },
                        },
                    ],
                    held: None,
                }],
            }],
            artboard_name: "rec_Launch".to_owned(),
            artboard_component: ComponentId(1),
            artboard_plan: vec![1, 2, 3, 4],
            artboard_assets: vec![SceneAsset::PlatformFont { italic: false }],
            takes: vec![TakeProgram {
                name: "demo".to_owned(),
                file: "recordings/launch.pr".to_owned(),
                times: vec![TakeNextTime { row: ResourceId(0), hour: 9, minute: 0 }],
                connection: Some(ResourceId(1)),
                answers: vec![TakeAnswered { row: TakeHostRow::Fact(FactId(0)), value: Value::Bool(true) }],
                settings: TakeSettings { size: Some((393, 852)), dark: Some(true), reduce_motion: Some(false), text_size: Some(17.0) },
                duration_ms: 2_000,
                steps: vec![
                    TakeStep {
                        index: 0,
                        span: (4, 3),
                        timing: TakeStepTiming { start_ms: 0, lead_ms: 0, active_ms: 0, gap_ms: 0, after_ms: 0, duration_ms: 0, from: None },
                        action: TakeAction::Event { name: "opened".to_owned(), side: Place::Client, fields: vec![Value::text("pro")] },
                    },
                    TakeStep {
                        index: 1,
                        span: (5, 3),
                        timing: TakeStepTiming {
                            start_ms: 0,
                            lead_ms: 400,
                            active_ms: 90,
                            gap_ms: 0,
                            after_ms: 300,
                            duration_ms: 790,
                            from: Some((0.5, 0.5)),
                        },
                        action: TakeAction::Tap { id: "go".to_owned() },
                    },
                    TakeStep {
                        index: 2,
                        span: (6, 3),
                        timing: TakeStepTiming::default(),
                        action: TakeAction::Reply {
                            ext: ExternId(0),
                            reply: TakeReplyParts::Written(Plain::Fields(vec![("ok".to_owned(), Plain::Number(Number::new(1.0).unwrap()))])),
                        },
                    },
                    TakeStep {
                        index: 3,
                        span: (7, 3),
                        timing: TakeStepTiming::default(),
                        action: TakeAction::ScrollTo { id: "wheel".to_owned(), target: 5.0 },
                    },
                ],
            }],
        };
        let names = SceneNames::from_entries(vec![(ComponentId(0), ObjectId(2), "go".to_owned())]);

        let bytes = encode(&rec, &names, &plan).expect("encode .nuxrec");
        let (decoded_rec, decoded_names) = decode(&bytes, &plan).expect("decode .nuxrec");
        assert_eq!(decoded_rec, rec);
        assert_eq!(decoded_names, names);

        // Wrong plan identity must be rejected.
        let other = minimal_plan("other-exp");
        assert!(matches!(decode(&bytes, &other), Err(RecordingError::OtherPlan { .. })));

        // Legacy v3 `.nuxrec` blobs must be cleanly rejected with UnknownVersion.
        let mut stale = bytes.clone();
        if let Some(version_bytes) = stale.get_mut(4..6) {
            version_bytes.copy_from_slice(&3u16.to_le_bytes());
        }
        assert_eq!(decode(&stale, &plan), Err(RecordingError::UnknownVersion { found: 3, known: RECORDING_FORMAT_VERSION }));
    }
}
