//! Compiled recording records, written beside (and never inside) the shipped
//! Experience plan.
//!
//! Each recording component (any non-root component whose view writes a
//! `recording-device`) lowers into one [`CompiledRecording`] holding its
//! component name, size, root `keyframes` block, work area, every
//! `nux/recording` tag in its view with written attributes (rests filled in),
//! view placement, heading range (`from=` / `to=`), keyed attribute tracks
//! (with generalized held-value progress tracks for non-eased attributes), and
//! its own standalone artboard built apart from the shipped scene.

use std::collections::{HashMap, HashSet};

use primer_plan::recording::{
    NuxRecording, NuxRecordingAttribute, NuxRecordingCurve, NuxRecordingHeldProgress, NuxRecordingKey, NuxRecordingNumberKey, NuxRecordingTag, NuxRecordingTrack, NuxRecordingValue,
};
use primer_plan::take::{
    TakeAction, TakeAnswered, TakeHostRow, TakeNextTime, TakeProgram, TakeReplyParts, TakeSettings, TakeStep, TakeStepTiming, TakeSwipeDirection, TakeTyped,
};

use crate::check::meter::Meter;
use crate::checked::{
    AttributeDecl, Checked, Curve, Ease, Expr, ExprKind, HostTagDecl, HostTagValue, Mark, Shown, Typed,
};
use crate::emit::test::{Act, CompiledTest, HostRow, ReplyParts, TestKind};
use crate::library;
use crate::refusals::Refused;
use crate::take_clock::{self, StepTiming, SwipeDirection};
use crate::words;

/// One recording component's standalone artboard, built by Nux's own view emit
/// apart from [`super::ForHost::scene`] and [`super::ForHost::names`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RecordingArtboard {
    /// Artboard name written into the scene (`rec_<Component>`).
    pub name: String,
    /// Standalone `.riv` scene (bytes, addresses, assets) for this recording alone.
    pub scene: super::scene::Scene,
    /// Standalone object names for this recording alone.
    pub names: primer_plan::SceneNames,
}

/// One compiled recording, exposed on [`super::ForHost::recordings`] and
/// never embedded in the shipped plan or scene.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledRecording {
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
    /// Each `nux/recording` tag in the component's view, in source order,
    /// with rests filled in.
    pub tags: Vec<RecordingTag>,
    /// Standalone artboard (`rec_<Component>`) built from the recording's view.
    pub artboard: RecordingArtboard,
    /// Compiled take programs referenced by `recording-device` tags in this
    /// recording, in first-referenced order. Never embedded in the shipped plan.
    pub takes: Vec<TakeProgram>,
}

impl CompiledRecording {
    /// Looks up a referenced [`TakeProgram`] by name.
    pub fn take(&self, name: &str) -> Option<&TakeProgram> {
        self.takes.iter().find(|take| take.name == name)
    }

    /// Converts this recording into the compiler-free [`NuxRecording`]
    /// descriptor consumed by `browser-host` and stage readers.
    pub fn to_nux_recording(&self) -> NuxRecording {
        NuxRecording {
            file: self.file.clone(),
            component: self.component.clone(),
            width: self.width,
            height: self.height,
            keyframes: self.keyframes.clone(),
            duration_ms: self.duration_ms,
            work_start_ms: self.work_start_ms,
            work_end_ms: self.work_end_ms,
            tags: self.tags.iter().map(to_nux_tag).collect(),
            artboard_name: self.artboard.name.clone(),
            artboard_bytes: self.artboard.scene.file.clone(),
            artboard_assets: self.artboard.scene.assets.clone(),
            takes: self.takes.clone(),
        }
    }
}

/// Where a [`RecordingTag`]'s node lives inside [`CompiledRecording::artboard`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordingTagNode {
    /// Name written on the tag's `LayoutComponent` node (`ComponentBase::namePropertyKey`):
    /// its authored `id` when present, or a unique fallback (`<tag>#<index>`).
    pub name: String,
    /// Zero-based local object id of the tag's `LayoutComponent` node within
    /// the recording artboard's records (counting from the artboard at `0`).
    pub local_id: u32,
}

/// One `nux/recording` tag inside a recording component's view.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingTag {
    pub id: Option<String>,
    pub tag: String,
    /// Node identity of this tag inside [`CompiledRecording::artboard`].
    pub node: RecordingTagNode,
    pub attributes: Vec<RecordingAttribute>,
    pub box_attributes: Vec<RecordingBoxAttribute>,
    pub place: RecordingTagPlace,
    /// Active range (`from=` / `to=`) written on this tag's heading in the
    /// recording's `keyframes` block, in milliseconds.
    pub range: RecordingRange,
    /// Keyed attributes of this tag from the recording's `keyframes` block,
    /// one track per keyed attribute in first-written order.
    pub tracks: Vec<RecordingTrack>,
}

impl RecordingTag {
    /// Looks up an attribute by name.
    pub fn attribute(&self, name: &str) -> Option<&RecordingValue> {
        self.attributes.iter().find(|attr| attr.name == name).map(|attr| &attr.value)
    }

    /// Looks up a keyed track by attribute name.
    pub fn track(&self, attribute: &str) -> Option<&RecordingTrack> {
        self.tracks.iter().find(|track| track.attribute == attribute)
    }
}

/// Active range (`from=` / `to=`) of a [`RecordingTag`] in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RecordingRange {
    /// Start of the active range in milliseconds (`None` means block start).
    pub from_ms: Option<f64>,
    /// End of the active range in milliseconds (`None` means block end).
    pub to_ms: Option<f64>,
}

/// One keyed attribute on a [`RecordingTag`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingTrack {
    pub attribute: String,
    /// Keys in ascending time order (time in ms, value, curve starting at it).
    pub keys: Vec<RecordingKey>,
    /// Derived segment and progress tracks for held attributes (`boolean`,
    /// `element-id`, etc.), `None` for continuously eased attributes
    /// (`number`, `time`).
    pub held: Option<RecordingHeldProgress>,
}

/// One key inside a [`RecordingTrack`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingKey {
    pub time_ms: f64,
    pub value: RecordingValue,
    pub curve: RecordingCurve,
}

/// Generalized held-value progress tracks for any non-eased keyed attribute:
/// `segment_keys` holds key index `i` with [`RecordingCurve::Hold`] (naming
/// the active key), while `progress_keys` eases from `i` to `i + 1` along
/// key `i`'s authored curve so `progress - segment` gives the eased progress
/// toward the next key at any moment.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingHeldProgress {
    pub segment_keys: Vec<RecordingNumberKey>,
    pub progress_keys: Vec<RecordingNumberKey>,
}

/// One numeric key in a [`RecordingHeldProgress`] track.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingNumberKey {
    pub time_ms: f64,
    pub value: f64,
    pub curve: RecordingCurve,
}

/// Easing curve starting at a [`RecordingKey`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RecordingCurve {
    Linear,
    Hold,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    SpringBounce(f32),
    SpringPhysics { stiffness: f32, damping: f32, mass: f32 },
}

/// One resolved attribute on a [`RecordingTag`] (written or filled to rest).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingAttribute {
    pub name: String,
    pub value: RecordingValue,
}

/// Resolved value of a [`RecordingAttribute`].
#[derive(Debug, Clone, PartialEq)]
pub enum RecordingValue {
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

impl RecordingValue {
    /// For a [`RecordingValue::TimeMs`], the value in seconds.
    pub fn seconds(&self) -> Option<f64> {
        match self {
            Self::TimeMs(ms) => Some(*ms / 1000.0),
            _ => None,
        }
    }
}

/// One resolved placement/box attribute on a `layout="box"` tag (such as
/// `recording-device`).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingBoxAttribute {
    pub name: String,
    pub value: RecordingBoxValue,
}

/// Resolved value of a [`RecordingBoxAttribute`].
#[derive(Debug, Clone, PartialEq)]
pub enum RecordingBoxValue {
    Number(f64),
    Percent(f64),
    Keyword(String),
}

/// One enclosing element above a [`RecordingTag`] in its component's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingParent {
    pub tag: String,
    pub id: Option<String>,
}

/// Where a [`RecordingTag`] stands inside its component's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingTagPlace {
    /// Enclosing view elements from outermost to direct parent.
    pub parents: Vec<RecordingParent>,
    /// Zero-based position among its parent's direct children as written.
    pub child_index: usize,
}

/// Emits one [`CompiledRecording`] per valid recording component in `program`,
/// in source/file order, without touching the shipped plan or scene.
pub(super) fn emit_recordings(
    program: &Checked,
    header: &super::Header<'_>,
    tests: &[CompiledTest],
    meter: &Meter,
    with_scene: bool,
) -> Result<Vec<CompiledRecording>, Refused> {
    let mut takes_by_name: HashMap<&str, &CompiledTest> = HashMap::new();
    if !tests.is_empty() {
        for test in meter.each(tests) {
            if test.kind == TestKind::Take {
                takes_by_name.entry(test.name.as_str()).or_insert(test);
            }
        }
        if meter.out() {
            return Err(super::out_of_work(program, meter));
        }
    }
    let mut out = Vec::new();
    for (comp_index, component) in meter.each(program.components.iter().enumerate()) {
        let Some(rec) = &component.recording else { continue };
        let file_stem = program.files.get(component.file.0).map_or("", |f| f.path.as_str());
        let file = format!("{file_stem}{}", words::SOURCE_EXTENSION);
        let block = program.keyframes.get(rec.keyframes);
        let keyframes = block.map_or_else(String::new, |b| b.name.text.clone());
        let duration_ms = block.and_then(|b| b.length()).unwrap_or(0.0);
        let work_start_ms = block.and_then(|b| b.work_start).map_or(0.0, |m| mark_ms(m, duration_ms));
        let work_end_ms = block.and_then(|b| b.work_end).map_or(duration_ms, |m| mark_ms(m, duration_ms));
        let mut tags = Vec::new();
        for tag in meter.each(&component.host_tags) {
            if tag.library != library::RECORDING {
                continue;
            }
            tags.push(emit_tag(tag, rec.keyframes, duration_ms, work_start_ms, meter));
        }
        if meter.out() {
            return Err(super::out_of_work(program, meter));
        }
        let mut takes = Vec::new();
        if !takes_by_name.is_empty() {
            let mut seen_takes: HashSet<&str> = HashSet::new();
            for tag in meter.each(&tags) {
                if tag.tag != library::RECORDING_DEVICE {
                    continue;
                }
                let Some(RecordingValue::Take(take_name)) = tag.attribute("take") else { continue };
                if !seen_takes.insert(take_name.as_str()) {
                    continue;
                }
                if let Some(compiled_take) = takes_by_name.get(take_name.as_str()).copied()
                    && let Some(program) = lower_take_metered(compiled_take, Some(meter))
                {
                    takes.push(program);
                }
            }
            if meter.out() {
                return Err(super::out_of_work(program, meter));
            }
        }
        let artboard = if with_scene {
            super::emit_recording_artboard(program, header, meter, comp_index, &mut tags)?
        } else {
            RecordingArtboard::default()
        };
        if meter.out() {
            return Err(super::out_of_work(program, meter));
        }
        out.push(CompiledRecording {
            file,
            component: component.name.text.clone(),
            width: rec.width,
            height: rec.height,
            keyframes,
            duration_ms,
            work_start_ms,
            work_end_ms,
            tags,
            artboard,
            takes,
        });
    }
    if meter.out() {
        return Err(super::out_of_work(program, meter));
    }
    Ok(out)
}

/// Lowers a compiled `take` ([`CompiledTest`] with [`TestKind::Take`]) into a
/// compiler-free [`TakeProgram`] with explicit lead/active/after timing on the
/// take's fixed clock. Returns `None` for non-take tests.
pub fn lower_take(test: &CompiledTest) -> Option<TakeProgram> {
    lower_take_metered(test, None)
}

fn lower_take_metered(test: &CompiledTest, meter: Option<&Meter>) -> Option<TakeProgram> {
    if test.kind != TestKind::Take {
        return None;
    }
    if let Some(meter) = meter {
        let header_cost = test.name.len().saturating_add(test.file.len()).saturating_add(1);
        if !meter.charge(header_cost) {
            return None;
        }
    }
    let mut times = Vec::new();
    for time in &test.times {
        if let Some(meter) = meter
            && !meter.charge(1)
        {
            return None;
        }
        times.push(TakeNextTime { row: time.row, hour: time.hour, minute: time.minute });
    }
    let mut answers = Vec::new();
    for answered in &test.answers {
        if let Some(meter) = meter {
            if !meter.charge(1) || !charge_value(&answered.value, meter) {
                return None;
            }
        }
        answers.push(TakeAnswered { row: lower_host_row(answered.row), value: answered.value.clone() });
    }
    let settings = TakeSettings {
        size: test.settings.size,
        dark: test.settings.dark,
        reduce_motion: test.settings.reduce_motion,
        text_size: test.settings.text_size,
    };
    let mut steps = Vec::new();
    for (index, step) in test.steps.iter().enumerate() {
        if let Some(meter) = meter {
            if !meter.charge(1) || !charge_act(&step.act, meter) {
                return None;
            }
        }
        let timing = lower_step_timing(&step.act, step.timing);
        let action = lower_act(&step.act);
        steps.push(TakeStep {
            index,
            span: (step.span.start.line, step.span.start.column),
            timing,
            action,
        });
    }
    Some(TakeProgram {
        name: test.name.clone(),
        file: test.file.clone(),
        times,
        connection: test.connection,
        answers,
        settings,
        duration_ms: test.duration_ms.unwrap_or(0),
        steps,
    })
}

fn charge_value(value: &primer_plan::Value, meter: &Meter) -> bool {
    if !meter.charge(1) {
        return false;
    }
    match value {
        primer_plan::Value::Text(s) => meter.charge(s.len()),
        primer_plan::Value::Some(inner) => charge_value(inner, meter),
        primer_plan::Value::List(items) | primer_plan::Value::Record(items) => {
            for item in items {
                if !charge_value(item, meter) {
                    return false;
                }
            }
            true
        }
        primer_plan::Value::None
        | primer_plan::Value::Bool(_)
        | primer_plan::Value::Number(_)
        | primer_plan::Value::Moment(_)
        | primer_plan::Value::Duration(_) => true,
    }
}

fn charge_plain(plain: &primer_plan::Plain, meter: &Meter) -> bool {
    if !meter.charge(1) {
        return false;
    }
    match plain {
        primer_plan::Plain::Text(s) | primer_plan::Plain::Case(s) => meter.charge(s.len()),
        primer_plan::Plain::List(items) => {
            for item in items {
                if !charge_plain(item, meter) {
                    return false;
                }
            }
            true
        }
        primer_plan::Plain::Fields(fields) => {
            for (name, val) in fields {
                if !meter.charge(name.len()) || !charge_plain(val, meter) {
                    return false;
                }
            }
            true
        }
        primer_plan::Plain::None
        | primer_plan::Plain::Bool(_)
        | primer_plan::Plain::Number(_)
        | primer_plan::Plain::Duration(_) => true,
    }
}

fn charge_act(act: &Act, meter: &Meter) -> bool {
    match act {
        Act::Given { value, .. } => charge_value(value, meter),
        Act::Event { name, fields, .. } => {
            if !meter.charge(name.len()) {
                return false;
            }
            for field in fields {
                if !charge_value(field, meter) {
                    return false;
                }
            }
            true
        }
        Act::Tap(el)
        | Act::TapTwice(el)
        | Act::Press(el)
        | Act::SwipeElement { element: el, .. }
        | Act::Flick { element: el, .. }
        | Act::Scroll { element: el, .. }
        | Act::Drag { element: el, .. }
        | Act::ExpectHas(el)
        | Act::ExpectMissing(el) => meter.charge(el.id.len()),
        Act::Type { element, typed } => {
            let extra = match typed {
                Typed::Text(text) => text.len(),
                Typed::Enter => 0,
            };
            meter.charge(element.id.len().saturating_add(extra))
        }
        Act::Slide { element, .. } => meter.charge(element.id.len()),
        Act::Select { element, value } => meter.charge(element.id.len().saturating_add(value.len())),
        Act::Navigate { address, .. } => meter.charge(address.len()),
        Act::Reply { reply, .. } => match reply {
            ReplyParts::Fields(values) => {
                for v in values {
                    if !charge_value(v, meter) {
                        return false;
                    }
                }
                true
            }
            ReplyParts::One(v) => charge_value(v, meter),
            ReplyParts::Written(plain) => charge_plain(plain, meter),
        },
        Act::Fail { reason, message, .. } => meter.charge(reason.len().saturating_add(message.len())),
        Act::ExpectText { element, words } => meter.charge(element.id.len().saturating_add(words.len())),
        _ => true,
    }
}

fn lower_host_row(row: HostRow) -> TakeHostRow {
    match row {
        HostRow::Fact(id) => TakeHostRow::Fact(id),
        HostRow::Resource(id) => TakeHostRow::Resource(id),
        HostRow::Read(id) => TakeHostRow::Read(id),
    }
}

fn lower_direction(direction: SwipeDirection) -> TakeSwipeDirection {
    match direction {
        SwipeDirection::Up => TakeSwipeDirection::Up,
        SwipeDirection::Down => TakeSwipeDirection::Down,
        SwipeDirection::Left => TakeSwipeDirection::Left,
        SwipeDirection::Right => TakeSwipeDirection::Right,
    }
}

fn lower_step_timing(act: &Act, timing: Option<StepTiming>) -> TakeStepTiming {
    let raw = timing.unwrap_or(StepTiming { start_ms: 0, duration_ms: 0, from: None });
    match act {
        Act::Wait(ms) => TakeStepTiming {
            start_ms: raw.start_ms,
            lead_ms: 0,
            active_ms: (*ms).max(0),
            gap_ms: 0,
            after_ms: 0,
            duration_ms: raw.duration_ms,
            from: raw.from,
        },
        Act::TapTwice(_) => {
            let lead_ms = take_clock::GESTURE_LEAD_MS;
            let gap_ms = take_clock::DOUBLE_TAP_GAP_MS;
            let after_ms = take_clock::GESTURE_AFTER_MS;
            let active_ms = raw
                .duration_ms
                .saturating_sub(lead_ms)
                .saturating_sub(gap_ms)
                .saturating_sub(after_ms)
                .max(0)
                .checked_div(2)
                .unwrap_or(0);
            TakeStepTiming {
                start_ms: raw.start_ms,
                lead_ms,
                active_ms,
                gap_ms,
                after_ms,
                duration_ms: raw.duration_ms,
                from: raw.from,
            }
        }
        Act::Tap(_)
        | Act::Press(_)
        | Act::Type { .. }
        | Act::Slide { .. }
        | Act::Select { .. }
        | Act::Swipe
        | Act::SwipeBack
        | Act::SwipeElement { .. }
        | Act::Flick { .. }
        | Act::Scroll { .. }
        | Act::Drag { .. }
        | Act::PullSheet { .. }
        | Act::Back => {
            let lead_ms = take_clock::GESTURE_LEAD_MS;
            let after_ms = take_clock::GESTURE_AFTER_MS;
            let active_ms = raw.duration_ms.saturating_sub(lead_ms).saturating_sub(after_ms).max(0);
            TakeStepTiming {
                start_ms: raw.start_ms,
                lead_ms,
                active_ms,
                gap_ms: 0,
                after_ms,
                duration_ms: raw.duration_ms,
                from: raw.from,
            }
        }
        _ => TakeStepTiming {
            start_ms: raw.start_ms,
            lead_ms: 0,
            active_ms: 0,
            gap_ms: 0,
            after_ms: 0,
            duration_ms: raw.duration_ms,
            from: raw.from,
        },
    }
}

fn lower_act(act: &Act) -> TakeAction {
    match act {
        Act::Given { row, value } => TakeAction::Given { row: lower_host_row(*row), value: value.clone() },
        Act::ClockTo(at) => TakeAction::ClockTo(*at),
        Act::ClockBy(delta) => TakeAction::ClockBy(*delta),
        Act::Event { name, side, fields } => TakeAction::Event { name: name.clone(), side: *side, fields: fields.clone() },
        Act::Wait(ms) => TakeAction::Wait(*ms),
        Act::Tap(element) => TakeAction::Tap { id: element.id.clone() },
        Act::TapTwice(element) => TakeAction::TapTwice { id: element.id.clone() },
        Act::Press(element) => TakeAction::Press { id: element.id.clone() },
        Act::Type { element, typed } => TakeAction::Type {
            id: element.id.clone(),
            typed: match typed {
                Typed::Text(text) => TakeTyped::Text(text.clone()),
                Typed::Enter => TakeTyped::Enter,
            },
        },
        Act::Slide { element, .. } | Act::Select { element, .. } => TakeAction::Tap { id: element.id.clone() },
        Act::Swipe => TakeAction::Swipe,
        Act::SwipeBack => TakeAction::SwipeBack,
        Act::SwipeElement { element, direction, share } => {
            TakeAction::SwipeElement { id: element.id.clone(), direction: lower_direction(*direction), share: *share }
        }
        Act::Flick { element, direction } => TakeAction::Flick { id: element.id.clone(), direction: lower_direction(*direction) },
        Act::Scroll { element, x, y } => TakeAction::Scroll { id: element.id.clone(), x: *x, y: *y },
        Act::Drag { element, x, y } => TakeAction::Drag { id: element.id.clone(), x: *x, y: *y },
        Act::PullSheet { x, y } => TakeAction::PullSheet { x: *x, y: *y },
        Act::Back => TakeAction::Back,
        Act::AppCloses => TakeAction::AppCloses,
        Act::AppOpens => TakeAction::AppOpens,
        Act::Offline => TakeAction::Offline,
        Act::Online => TakeAction::Online,
        Act::Navigate { address, refused } => TakeAction::Navigate { address: address.clone(), refused: *refused },
        Act::Reply { ext, reply } => TakeAction::Reply {
            ext: *ext,
            reply: match reply {
                ReplyParts::Fields(values) => TakeReplyParts::Fields(values.clone()),
                ReplyParts::One(value) => TakeReplyParts::One(value.clone()),
                ReplyParts::Written(plain) => TakeReplyParts::Written(plain.clone()),
            },
        },
        Act::Fail { ext, code, reason, message } => TakeAction::Fail { ext: *ext, code: *code, reason: reason.clone(), message: message.clone() },
        Act::Size { width, height } => TakeAction::Size { width: *width, height: *height },
        Act::Scheme { dark } => TakeAction::Scheme { dark: *dark },
        Act::Motion { reduce } => TakeAction::Motion { reduce: *reduce },
        Act::TextSize(size) => TakeAction::TextSize(*size),
        Act::ExpectRoute(route) => TakeAction::ExpectRoute(*route),
        Act::ExpectEntry(entry) => TakeAction::ExpectEntry(*entry),
        Act::ExpectEnded => TakeAction::ExpectEnded,
        Act::ExpectHas(element) => TakeAction::ExpectHas { id: element.id.clone() },
        Act::ExpectMissing(element) => TakeAction::ExpectMissing { id: element.id.clone() },
        Act::ExpectText { element, words } => TakeAction::ExpectText { id: element.id.clone(), words: words.clone() },
        Act::On(device) => TakeAction::OnDevice { device: *device },
        Act::ExpectOwed(_)
        | Act::ExpectHeld(_)
        | Act::ExpectState { .. }
        | Act::ExpectSaved { .. }
        | Act::ExpectAsked { .. }
        | Act::ExpectRead { .. }
        | Act::ExpectConstant { .. }
        | Act::ExpectConstantRead { .. }
        | Act::ExpectSent { .. }
        | Act::ExpectNotSent { .. }
        | Act::ExpectCalled { .. }
        | Act::ExpectNotCalled { .. }
        | Act::ExpectHaptic { .. }
        | Act::ExpectNotHaptic { .. } => TakeAction::ExpectMachineOnly,
    }
}

fn to_nux_tag(tag: &RecordingTag) -> NuxRecordingTag {
    NuxRecordingTag {
        id: tag.id.clone(),
        tag: tag.tag.clone(),
        node_name: tag.node.name.clone(),
        local_id: tag.node.local_id,
        attributes: tag
            .attributes
            .iter()
            .map(|attr| NuxRecordingAttribute { name: attr.name.clone(), value: to_nux_value(&attr.value) })
            .collect(),
        from_ms: tag.range.from_ms,
        to_ms: tag.range.to_ms,
        tracks: tag.tracks.iter().map(to_nux_track).collect(),
    }
}

fn to_nux_track(track: &RecordingTrack) -> NuxRecordingTrack {
    NuxRecordingTrack {
        attribute: track.attribute.clone(),
        keys: track
            .keys
            .iter()
            .map(|key| NuxRecordingKey { time_ms: key.time_ms, value: to_nux_value(&key.value), curve: to_nux_curve(key.curve) })
            .collect(),
        held: track.held.as_ref().map(|held| NuxRecordingHeldProgress {
            segment_keys: held
                .segment_keys
                .iter()
                .map(|k| NuxRecordingNumberKey { time_ms: k.time_ms, value: k.value, curve: to_nux_curve(k.curve) })
                .collect(),
            progress_keys: held
                .progress_keys
                .iter()
                .map(|k| NuxRecordingNumberKey { time_ms: k.time_ms, value: k.value, curve: to_nux_curve(k.curve) })
                .collect(),
        }),
    }
}

fn to_nux_curve(curve: RecordingCurve) -> NuxRecordingCurve {
    match curve {
        RecordingCurve::Linear => NuxRecordingCurve::Linear,
        RecordingCurve::Hold => NuxRecordingCurve::Hold,
        RecordingCurve::Cubic { x1, y1, x2, y2 } => NuxRecordingCurve::Cubic { x1, y1, x2, y2 },
        RecordingCurve::SpringBounce(bounce) => NuxRecordingCurve::SpringBounce(bounce),
        RecordingCurve::SpringPhysics { stiffness, damping, mass } => NuxRecordingCurve::SpringPhysics { stiffness, damping, mass },
    }
}

fn to_nux_value(value: &RecordingValue) -> NuxRecordingValue {
    match value {
        RecordingValue::Number(n) => NuxRecordingValue::Number(*n),
        RecordingValue::Text(s) => NuxRecordingValue::Text(s.clone()),
        RecordingValue::Boolean(b) => NuxRecordingValue::Boolean(*b),
        RecordingValue::Choice(s) => NuxRecordingValue::Choice(s.clone()),
        RecordingValue::Id(id) => NuxRecordingValue::Id(id.clone()),
        RecordingValue::ElementId(id) => NuxRecordingValue::ElementId(id.clone()),
        RecordingValue::File(path) => NuxRecordingValue::File(path.clone()),
        RecordingValue::TimeMs(ms) => NuxRecordingValue::TimeMs(*ms),
        RecordingValue::Take(name) => NuxRecordingValue::Take(name.clone()),
    }
}

fn mark_ms(mark: Mark, duration_ms: f64) -> f64 {
    match mark {
        Mark::Time(ms) => ms,
        Mark::Percent(pct) => duration_ms * pct / 100.0,
    }
}

fn emit_tag(tag: &HostTagDecl, keyframes: usize, duration_ms: f64, work_start_ms: f64, meter: &Meter) -> RecordingTag {
    let written = |name: &str| {
        tag.attributes
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| to_value(&attr.value))
    };
    let mut attributes = Vec::new();
    let push = |out: &mut Vec<RecordingAttribute>, name: &str, default: RecordingValue| {
        let value = written(name).unwrap_or(default);
        out.push(RecordingAttribute { name: name.to_string(), value });
    };
    match tag.tag.text.as_str() {
        library::RECORDING_DEVICE => {
            if let Some(take) = written("take") {
                attributes.push(RecordingAttribute { name: "take".to_string(), value: take });
            }
            push(&mut attributes, "look", RecordingValue::Choice("3d".to_string()));
            push(&mut attributes, "shadow", RecordingValue::Choice("contact".to_string()));
            push(&mut attributes, "touches", RecordingValue::Choice("soft".to_string()));
            push(&mut attributes, "translate-x", RecordingValue::Number(0.0));
            push(&mut attributes, "translate-y", RecordingValue::Number(0.0));
            push(&mut attributes, "translate-z", RecordingValue::Number(0.0));
            push(&mut attributes, "rotate-x", RecordingValue::Number(0.0));
            push(&mut attributes, "rotate-y", RecordingValue::Number(0.0));
            push(&mut attributes, "rotate", RecordingValue::Number(0.0));
            push(&mut attributes, "scale", RecordingValue::Number(1.0));
            push(&mut attributes, "opacity", RecordingValue::Number(1.0));
            push(&mut attributes, "time", RecordingValue::TimeMs(0.0));
        }
        library::RECORDING_CAMERA => {
            push(&mut attributes, "yaw", RecordingValue::Number(0.0));
            push(&mut attributes, "pitch", RecordingValue::Number(0.0));
            push(&mut attributes, "roll", RecordingValue::Number(0.0));
            push(&mut attributes, "pan-x", RecordingValue::Number(0.0));
            push(&mut attributes, "pan-y", RecordingValue::Number(0.0));
            push(&mut attributes, "zoom", RecordingValue::Number(1.0));
            push(&mut attributes, "focal-length", RecordingValue::Number(50.0));
            push(&mut attributes, "aperture", RecordingValue::Number(0.0));
            push(&mut attributes, "focus", RecordingValue::Number(0.0));
            push(&mut attributes, "target", RecordingValue::ElementId(None));
            push(&mut attributes, library::RECORDING_TARGET_DEVICE, RecordingValue::Id(None));
            push(&mut attributes, "target-framing", RecordingValue::Number(0.5));
            push(&mut attributes, "target-strength", RecordingValue::Number(1.0));
        }
        library::RECORDING_AUDIO => {
            if let Some(file) = written("file") {
                attributes.push(RecordingAttribute { name: "file".to_string(), value: file });
            }
            push(&mut attributes, "volume", RecordingValue::Number(1.0));
            push(&mut attributes, "muted", RecordingValue::Boolean(false));
            push(&mut attributes, "playback-rate", RecordingValue::Number(1.0));
            push(&mut attributes, "current-time", RecordingValue::TimeMs(0.0));
        }
        library::RECORDING_EXPORT => {
            push(&mut attributes, "fps", RecordingValue::Number(60.0));
            push(&mut attributes, "poster", RecordingValue::TimeMs(work_start_ms));
            push(&mut attributes, "made-with-nuxie", RecordingValue::Boolean(true));
        }
        _ => {
            for attr in &tag.attributes {
                attributes.push(RecordingAttribute { name: attr.name.clone(), value: to_value(&attr.value) });
            }
        }
    }
    let box_attributes = meter.each(&tag.placement).filter_map(emit_box_attribute).collect();
    let place = RecordingTagPlace {
        parents: tag.place.parents.iter().map(|p| RecordingParent { tag: p.tag.clone(), id: p.id.clone() }).collect(),
        child_index: tag.place.child_index,
    };
    let join = tag.joins.iter().find(|join| join.animation.keyframes == keyframes);
    let range = RecordingRange {
        from_ms: join.and_then(|j| j.from).map(|m| mark_ms(m, duration_ms)),
        to_ms: join.and_then(|j| j.to).map(|m| mark_ms(m, duration_ms)),
    };
    let tracks = join.map_or_else(Vec::new, |j| emit_tracks(j, meter));
    RecordingTag {
        id: tag.id.as_ref().map(|id| id.text.clone()),
        tag: tag.tag.text.clone(),
        node: RecordingTagNode::default(),
        attributes,
        box_attributes,
        place,
        range,
        tracks,
    }
}

fn emit_tracks(join: &crate::checked::HostTagJoin, meter: &Meter) -> Vec<RecordingTrack> {
    let mut grouped: Vec<(String, bool, Vec<RecordingKey>)> = Vec::new();
    for frame in meter.each(&join.frames) {
        for key in meter.each(&frame.keys) {
            // A held value with no curve written switches at the next
            // key's time: it does not take the block's ease (UNIV-8213).
            let curve = match frame.curve {
                Some(curve) => to_curve(curve),
                None if !key.eases => RecordingCurve::Hold,
                None => to_curve(Ease::Curve(join.animation.curve)),
            };
            let entry = RecordingKey { time_ms: frame.at, value: to_value(&key.value), curve };
            if let Some((_, _, keys)) = grouped.iter_mut().find(|(name, _, _)| name == &key.attribute) {
                keys.push(entry);
            } else {
                grouped.push((key.attribute.clone(), key.eases, vec![entry]));
            }
        }
    }
    let mut tracks = Vec::with_capacity(grouped.len());
    for (attribute, eases, keys) in meter.each(grouped) {
        let held = (!eases).then(|| {
            let mut segment_keys = Vec::with_capacity(keys.len());
            let mut progress_keys = Vec::with_capacity(keys.len());
            for (index, key) in meter.each(keys.iter().enumerate()) {
                let value = index as f64;
                segment_keys.push(RecordingNumberKey { time_ms: key.time_ms, value, curve: RecordingCurve::Hold });
                progress_keys.push(RecordingNumberKey { time_ms: key.time_ms, value, curve: key.curve });
            }
            RecordingHeldProgress { segment_keys, progress_keys }
        });
        tracks.push(RecordingTrack { attribute, keys, held });
    }
    tracks
}

fn to_curve(curve: Ease) -> RecordingCurve {
    match curve {
        Ease::Curve(Curve::Linear) => RecordingCurve::Linear,
        Ease::Curve(Curve::Hold) => RecordingCurve::Hold,
        Ease::Curve(Curve::Cubic { x1, y1, x2, y2 }) => RecordingCurve::Cubic { x1, y1, x2, y2 },
        Ease::Curve(Curve::SpringBounce(bounce)) | Ease::Bounce(bounce) => RecordingCurve::SpringBounce(bounce),
        Ease::Physics { stiffness, damping, mass } => RecordingCurve::SpringPhysics { stiffness, damping, mass },
    }
}

fn to_value(value: &HostTagValue) -> RecordingValue {
    match value {
        HostTagValue::Number(n) => RecordingValue::Number(*n),
        HostTagValue::Text(s) => RecordingValue::Text(s.clone()),
        HostTagValue::Boolean(b) => RecordingValue::Boolean(*b),
        HostTagValue::Choice(s) => RecordingValue::Choice(s.clone()),
        HostTagValue::ViewId(id) => RecordingValue::Id(Some(id.clone())),
        HostTagValue::ElementId(id) => RecordingValue::ElementId(id.clone()),
        HostTagValue::File(path) => RecordingValue::File(path.clone()),
        HostTagValue::TimeMs(ms) => RecordingValue::TimeMs(*ms),
        HostTagValue::Take(name) => RecordingValue::Take(name.clone()),
    }
}

fn emit_box_attribute(attr: &AttributeDecl) -> Option<RecordingBoxAttribute> {
    let value = match &attr.value {
        Shown::Fixed(Expr { kind: ExprKind::Number(n), .. }) => RecordingBoxValue::Number(*n),
        Shown::Fixed(Expr { kind: ExprKind::Text(s), .. }) => RecordingBoxValue::Keyword(s.clone()),
        Shown::Percent(p) => RecordingBoxValue::Percent(*p),
        Shown::Keyword(k) => RecordingBoxValue::Keyword(k.clone()),
        _ => return None,
    };
    Some(RecordingBoxAttribute { name: attr.name.text.clone(), value })
}

/// One custom property track on a recording tag node, collected while tag
/// nodes are drawn so the recording's linear animation can key it.
pub(super) struct RecordingTagKeyedTrack {
    pub(super) local_id: u32,
    pub(super) property_key: u16,
    pub(super) keys: Vec<RecordingTagKeyedKey>,
}

/// One key inside a [`RecordingTagKeyedTrack`].
pub(super) enum RecordingTagKeyedKey {
    Number { time_ms: f64, value: f32, curve: RecordingCurve },
    Boolean { time_ms: f64, value: bool },
}

/// Number stored in a recording tag node's `CustomPropertyNumber` for a key
/// value: degrees stay degrees, times are stored in seconds, and camera
/// `aperture` is stored as openness (`1 / f`, `0` for off).
pub(super) fn custom_property_key_number(tag_kind: &str, attr: &str, value: &RecordingValue) -> f32 {
    match value {
        RecordingValue::TimeMs(ms) => (*ms / 1000.0) as f32,
        RecordingValue::Number(n) => {
            let held = if tag_kind == library::RECORDING_CAMERA && attr == "aperture" && *n != 0.0 {
                1.0 / *n
            } else {
                *n
            };
            held as f32
        }
        _ => 0.0,
    }
}

/// Resting number stored on a recording tag node's `CustomPropertyNumber` for
/// attribute `attr`, matching [`custom_property_key_number`].
pub(super) fn custom_property_rest_number(tag: &RecordingTag, attr: &str) -> f32 {
    tag.attribute(attr).map_or(0.0, |value| custom_property_key_number(&tag.tag, attr, value))
}

/// Hold keys for the `shown` boolean custom property produced from a heading's
/// `from=` / `to=` range, matching the older form's `shown_keys`.
pub(super) fn shown_keys(from_ms: Option<f64>, to_ms: Option<f64>) -> Vec<(f64, bool)> {
    match (from_ms.filter(|f| *f > 0.0), to_ms) {
        (_, Some(to)) if to <= 0.0 => vec![(0.0, false)],
        (Some(from), to) => [(0.0, false), (from, true)].into_iter().chain(to.map(|t| (t, false))).collect(),
        (None, to) => [(0.0, true)].into_iter().chain(to.map(|t| (t, false))).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::emit_recording_artboard;
    use crate::{Header, check};

    /// UNIV-8240 round 4 P2: when `meter` hits `spent == budget` on entry to
    /// `emit_recordings`, during tag/track emission, or right between two
    /// recording components, `emit_recordings` must return `Err(limit.work)`
    /// rather than letting `meter.each(...)` exit the loop early and returning
    /// `Ok` with omitted recordings.
    #[test]
    #[allow(clippy::panic, clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
    fn emit_recordings_refuses_when_meter_reaches_exact_budget_boundary() {
        let main = "\
routes nav
  home \"/\"

event client go()

component App
  on go
    open

  action open
    nav = push(nav, path(\"home\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Home(close=close)  presentation=\"sheet\" swipe=\"close\"

component Home
  props
    close: action

  view
    column
      button id=\"close\" press=close
        text \"Close\"

take intro
  event go
  expect route home
  tap \"close\"
  expect ended
";
        let recs = "\
use recording-device from \"nux/recording\"

keyframes launch_a
  \"phone\"
    0s  scale=1
    1s  scale=1.1

keyframes launch_b
  \"phone\"
    0s  scale=1
    1s  scale=1.2

component RecA
  view
    column width=360 height=640 animation=\"launch_a\"
      recording-device id=\"phone\" take=intro width=\"80%\"

component RecB
  view
    column width=360 height=640 animation=\"launch_b\"
      recording-device id=\"phone\" take=intro width=\"80%\"
";
        let files = [("main.pr", main), ("recordings/two.pr", recs)];
        let program = check(&files, "main").unwrap_or_else(|refused| panic!("program checks clean: {refused:#?}"));
        let header = Header { app: "app", experience: "meter-boundary", version: 1 };

        // Baseline: full emission succeeds for both recordings with and without scenes.
        let full_no_scene = Meter::new(u64::MAX);
        let ok_no_scene = emit_recordings(&program, &header, &[], &full_no_scene, false)
            .unwrap_or_else(|refused| panic!("unbounded emit_recordings(false) failed: {refused:#?}"));
        assert_eq!(ok_no_scene.len(), 2);
        let spent_no_scene = full_no_scene.work().spent;

        let full_with_scene = Meter::new(u64::MAX);
        let ok_with_scene = emit_recordings(&program, &header, &[], &full_with_scene, true)
            .unwrap_or_else(|refused| panic!("unbounded emit_recordings(true) failed: {refused:#?}"));
        assert_eq!(ok_with_scene.len(), 2);
        let spent_with_scene = full_with_scene.work().spent;

        // Every budget strictly below `spent_no_scene` must return `Err(limit.work)`,
        // never `Ok` with omitted recordings or truncated tags/tracks.
        for budget in 0..spent_no_scene {
            let meter = Meter::new(budget);
            let result = emit_recordings(&program, &header, &[], &meter, false);
            let Err(refused) = result else {
                panic!("with_scene=false budget={budget} (< {spent_no_scene}) returned Ok instead of limit.work");
            };
            assert!(refused.ran_out, "budget={budget}: expected ran_out=true, got {refused:#?}");
            assert!(
                refused.refusals.iter().any(|r| r.id == "limit.work"),
                "budget={budget}: expected limit.work, got {:#?}",
                refused.refusals
            );
        }
        let exact_no_scene = Meter::new(spent_no_scene);
        assert_eq!(emit_recordings(&program, &header, &[], &exact_no_scene, false).unwrap().len(), 2);

        // Measure the exact work spent right after RecA finishes with `with_scene = true`,
        // so `budget == spent_after_first` lands on `spent == budget` before RecB's iteration.
        let probe = Meter::new(u64::MAX);
        let rec_a_index = program
            .components
            .iter()
            .position(|c| c.name.text == "RecA")
            .expect("RecA component present");
        assert!(
            program.components[..rec_a_index].iter().all(|c| c.recording.is_none()),
            "expected only non-recording components before RecA"
        );
        // Charge `rec_a_index + 1` outer loop iterations up through RecA.
        assert!(probe.charge(rec_a_index.saturating_add(1)));
        let rec_a = &program.components[rec_a_index];
        let rec_a_meta = rec_a.recording.as_ref().expect("RecA is a recording");
        let block = program.keyframes.get(rec_a_meta.keyframes);
        let duration_ms = block.and_then(|b| b.length()).unwrap_or(0.0);
        let work_start_ms = block.and_then(|b| b.work_start).map_or(0.0, |m| mark_ms(m, duration_ms));
        let mut rec_a_tags = Vec::new();
        for tag in probe.each(&rec_a.host_tags) {
            if tag.library == library::RECORDING {
                rec_a_tags.push(emit_tag(tag, rec_a_meta.keyframes, duration_ms, work_start_ms, &probe));
            }
        }
        emit_recording_artboard(&program, &header, &probe, rec_a_index, &mut rec_a_tags)
            .unwrap_or_else(|refused| panic!("RecA artboard probe failed: {refused:#?}"));
        let spent_after_first = probe.work().spent;
        assert!(spent_after_first < spent_with_scene);

        for budget in [
            0,
            1,
            spent_after_first.saturating_sub(1),
            spent_after_first,
            spent_after_first.saturating_add(1),
            spent_with_scene.saturating_sub(1),
        ] {
            let meter = Meter::new(budget);
            let result = emit_recordings(&program, &header, &[], &meter, true);
            let Err(refused) = result else {
                panic!("with_scene=true budget={budget} (< {spent_with_scene}) returned Ok instead of limit.work");
            };
            assert!(refused.ran_out, "with_scene=true budget={budget}: expected ran_out=true, got {refused:#?}");
            assert!(
                refused.refusals.iter().any(|r| r.id == "limit.work"),
                "with_scene=true budget={budget}: expected limit.work, got {:#?}",
                refused.refusals
            );
        }
        let exact_with_scene = Meter::new(spent_with_scene);
        assert_eq!(emit_recordings(&program, &header, &[], &exact_with_scene, true).unwrap().len(), 2);
    }
}
