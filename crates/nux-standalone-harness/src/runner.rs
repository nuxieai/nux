//! Pure-client standalone runner for compiled Primer `.test.pr` and `take`
//! suites on top of `nux-client-host`, `nux-machine`, and [`Engine`].

use core::fmt;

use nux_client_host::{CATCH_UP_LIMIT, CatchUp, Device, device_resource};
use nux_machine::{
    CapabilityGate, CommandValue, Declined, Effect, Ending, Environment, Event, EventKind,
    FactKnown, Failure as MachineFailure, FailureCode, Heard, Held as MachineHeld, HeldAnswer,
    Instance, Key, Known, KnownFact, KnownItem, Marks, Moment, OnStack, Place as Placed, Record,
    RecordId, Reply, ResourceState, Saved, Sent, Shown as MachineShown, Side, Step, SwipeDoes,
    Trigger, View, begin, begin_at_rest_with_gate, noted, page, rested_with_gate, step_with_gate,
    swipe_would,
};
use primer_compile::syntax::Span;
use primer_compile::{
    Act, CalledValue, Compare, CompiledTest, Element, ElementOn, HostRead, HostRow, IfSide,
    NextTime, ReadIs, ReadPart, ReplyParts, RootRow, RowKeyLiteral, SentValue, ShapeName,
    StateRead, Stated, StepTiming, SwipeDirection, TestKind, TestSettings, Typed, WithinKey, Words,
};
use primer_folder::{
    Built, NeedsScreen, TestFailure, TestRunner, Tested, TestedProperty, TestedValue, Written,
};
use primer_plan::{
    ArmRoute, BindingId, ComponentId, EntryId, ExternId, HandlerId, Number, ObjectId, Place, Plain,
    Plan, Presentation, ReadId, RegionId, RowId, SceneNames, StrId, Swipe, TypeId, TypeKind, Value,
};

use crate::Engine;
use crate::properties::{
    NavigateFailed, SwipeStill, is_placed_step, live_top_properties_in, next_of_day, node_at,
    physical_path, property_in_view, select_has_enabled_option_in,
};

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;
const TAP: &str = "tap";
const CHANGE: &str = "change";
const SUBMIT: &str = "submit";
const VALUE: &str = "value";

/// Screen usability state evaluated after a silent `resource` transport failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadScreenState {
    /// Active top screen retains visible fallback content and usable controls.
    FallbackVisible,
    /// Navigation stack is empty only because another live startup read or
    /// mutation is still pending.
    TransientStartupWait,
    /// Active top screen (or empty stack with nothing else pending) leaves the
    /// user blocked with no usable fallback.
    Blocking(&'static str),
}

/// Standalone pure-client [`TestRunner`] with zero server host dependency.
#[derive(Debug, Default, Clone, Copy)]
pub struct StandaloneTestRunner;

impl TestRunner for StandaloneTestRunner {
    fn run(
        &self,
        built: &Built,
        files: &[(&str, &str)],
        label: &str,
        collect_properties: bool,
    ) -> Vec<Tested> {
        let plan = built.loaded_plan();
        built
            .tests
            .iter()
            .map(|test| run_one(label, files, plan, &built.names, test, collect_properties))
            .collect()
    }
}

/// Runs every test and take of `built` through [`StandaloneTestRunner`].
pub fn test_folder(built: &Built, files: &[(&str, &str)], label: &str) -> Vec<Tested> {
    primer_folder::test_with_runner(built, files, label, &StandaloneTestRunner)
}

/// Like [`test_folder`], snapshotting live element properties on the top
/// presented screen at the end of each passing component/take test.
pub fn test_folder_with_properties(
    built: &Built,
    files: &[(&str, &str)],
    label: &str,
) -> Vec<Tested> {
    primer_folder::test_with_properties_and_runner(built, files, label, &StandaloneTestRunner)
}

fn named(plan: &Plan, id: StrId) -> String {
    plan.tables().string(id).unwrap_or("?").to_owned()
}

fn extern_name(plan: &Plan, ext: ExternId) -> String {
    plan.tables()
        .externs
        .get(ext.index())
        .map_or_else(|| "?".to_owned(), |row| named(plan, row.name))
}

fn extern_key(plan: &Plan, ext: ExternId) -> (Option<String>, Place, String) {
    let t = plan.tables();
    let Some(row) = t.externs.get(ext.index()) else {
        return (None, Place::Client, "?".to_owned());
    };
    let library = match row.by {
        primer_plan::AnsweredBy::Library(path) => t.string(path).map(str::to_owned),
        primer_plan::AnsweredBy::App
        | primer_plan::AnsweredBy::Steps
        | primer_plan::AnsweredBy::Function { .. } => None,
    };
    (library, row.place, named(plan, row.name))
}

pub(crate) fn one_declaration(plan: &Plan, ext: ExternId, other: ExternId) -> bool {
    ext == other || extern_key(plan, ext) == extern_key(plan, other)
}

fn rows_of(plan: &Plan, ext: ExternId) -> Vec<ExternId> {
    (0..plan.tables().externs.len())
        .filter_map(|at| u32::try_from(at).ok())
        .map(ExternId)
        .filter(|row| one_declaration(plan, ext, *row))
        .collect()
}

fn shape_fields(plan: &Plan, ty: TypeId) -> Vec<(String, TypeId)> {
    let tables = plan.tables();
    let Some(TypeKind::Shape { fields, .. }) = tables.types.get(ty.index()) else {
        return Vec::new();
    };
    fields
        .iter()
        .filter_map(|field| tables.fields.get(field.index()))
        .map(|field| (named(plan, field.name), field.ty))
        .collect()
}

fn extern_params(plan: &Plan, ext: ExternId) -> Vec<(String, TypeId)> {
    plan.tables()
        .externs
        .get(ext.index())
        .map_or_else(Vec::new, |row| shape_fields(plan, row.params))
}

fn inside_optional(plan: &Plan, ty: TypeId) -> TypeId {
    match plan.tables().type_kind(ty) {
        Some(TypeKind::Optional(inner)) => *inner,
        _ => ty,
    }
}

fn shape_type_within(plan: &Plan, ty: TypeId, path: &[String]) -> Option<TypeId> {
    let mut ty = ty;
    for name in path {
        ty = shape_fields(plan, inside_optional(plan, ty))
            .into_iter()
            .find(|(field, _)| field == name)?
            .1;
    }
    Some(ty)
}

fn written_type(
    plan: &Plan,
    ext: ExternId,
    parameter: &str,
    path: &[String],
    value: &Value,
) -> Option<TypeId> {
    let types: Vec<TypeId> = rows_of(plan, ext)
        .into_iter()
        .filter_map(|row| {
            let (_, ty) = extern_params(plan, row)
                .into_iter()
                .find(|(name, _)| name == parameter)?;
            shape_type_within(plan, ty, path)
        })
        .collect();
    types
        .iter()
        .copied()
        .find(|ty| plan.tables().fits(value, *ty))
        .or_else(|| types.first().copied())
}

struct Carried<'v> {
    name: String,
    ty: TypeId,
    value: &'v Value,
}

fn carried<'v>(plan: &Plan, row: ExternId, values: &'v [Value]) -> Vec<Carried<'v>> {
    extern_params(plan, row)
        .into_iter()
        .zip(values)
        .map(|((name, ty), value)| Carried { name, ty, value })
        .collect()
}

enum AtPath<'v> {
    Field(TypeId, &'v Value),
    Absent,
    Missing,
}

fn within<'v>(plan: &Plan, ty: TypeId, value: &'v Value, path: &[String]) -> AtPath<'v> {
    let mut at = (ty, value);
    for name in path {
        let ty = inside_optional(plan, at.0);
        let value = match at.1 {
            Value::None if ty != at.0 => return AtPath::Absent,
            Value::Some(inner) if ty != at.0 => &**inner,
            value => value,
        };
        let fields = shape_fields(plan, ty);
        let Some(index) = fields.iter().position(|(field, _)| field == name) else {
            return AtPath::Missing;
        };
        let (Value::Record(values), Some((_, field))) = (value, fields.get(index)) else {
            return AtPath::Missing;
        };
        let Some(value) = values.get(index) else {
            return AtPath::Missing;
        };
        at = (*field, value);
    }
    AtPath::Field(at.0, at.1)
}

#[derive(Clone, Copy)]
enum Wanted<'w> {
    Value(&'w Value),
    Stated(&'w Stated),
}

fn holds(
    plan: &Plan,
    row: ExternId,
    carried: &[Carried<'_>],
    parameter: &str,
    path: &[String],
    wanted: Wanted<'_>,
) -> bool {
    if let Wanted::Stated(Stated { rows: Some(rows), .. }) = wanted
        && !rows.contains(&row)
    {
        return false;
    }
    let reached = match carried.iter().find(|carried| carried.name == parameter) {
        Some(at) => within(plan, at.ty, at.value, path),
        None => AtPath::Absent,
    };
    match (reached, wanted) {
        (AtPath::Field(_, value), Wanted::Value(want)) => value == want,
        (AtPath::Field(ty, value), Wanted::Stated(stated)) => plan
            .tables()
            .taken_as(ty, &stated.plain)
            .is_some_and(|taken| taken == *value),
        (AtPath::Absent, Wanted::Value(want)) => *want == Value::None,
        (AtPath::Absent, Wanted::Stated(stated)) => stated.plain == Plain::None,
        (AtPath::Missing, _) => false,
    }
}

enum Want<'w> {
    Value(Value),
    Stated(&'w Stated),
}

impl Want<'_> {
    fn as_wanted(&self) -> Wanted<'_> {
        match self {
            Want::Value(value) => Wanted::Value(value),
            Want::Stated(stated) => Wanted::Stated(stated),
        }
    }
}

fn sent_wanted(field: &SentValue) -> Option<Wanted<'_>> {
    match &field.value {
        Compare::Written(value) => Some(Wanted::Value(value)),
        Compare::Stated(stated) => Some(Wanted::Stated(stated)),
        Compare::Answer(_) => None,
    }
}

fn sent_spelled(field: &SentValue) -> String {
    core::iter::once(field.parameter.as_str())
        .chain(field.path.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(".")
}

fn holds_field(plan: &Plan, row: ExternId, carried: &[Carried<'_>], field: &SentValue) -> bool {
    sent_wanted(field)
        .is_some_and(|wanted| holds(plan, row, carried, &field.parameter, &field.path, wanted))
}

fn spelled_state(read: &StateRead, parts: usize) -> String {
    let mut out = read.name.clone();
    for part in read.path.iter().take(parts) {
        match part {
            ReadPart::Field { name, .. } => out.push_str(&format!(".{name}")),
            ReadPart::Key { name, .. } => out.push_str(&format!("[{name}]")),
            ReadPart::Item(at) => out.push_str(&format!("[{at}]")),
        }
    }
    out
}

fn at_key<'v>(whole: &'v Value, key: u32, path: &[ReadPart]) -> Option<&'v Value> {
    let Value::Record(entries) = whole else {
        return None;
    };
    let mut at = entries.get(key as usize)?;
    for part in path {
        let (ReadPart::Field { at: field, .. } | ReadPart::Key { at: field, .. }) = part else {
            return None;
        };
        at = match at {
            Value::Record(fields) => fields.get(*field as usize)?,
            Value::Some(inner) => match &**inner {
                Value::Record(fields) => fields.get(*field as usize)?,
                _ => return None,
            },
            _ => return None,
        };
    }
    Some(at)
}

fn key_at(read: &HostRead) -> u32 {
    match read.key {
        ReadPart::Key { at, .. } | ReadPart::Field { at, .. } => at,
        ReadPart::Item(at) => at,
    }
}

fn with_key(read: &HostRead, key: &str) -> String {
    let mut out = format!(
        "{}[{}]",
        read.base,
        primer_compile::words::quoted(key).unwrap_or_default()
    );
    for part in &read.path {
        if let ReadPart::Field { name, .. } = part {
            out.push('.');
            out.push_str(name);
        }
    }
    out
}

fn read_at(read: &HostRead, whole: &Value, key: u32) -> Option<Value> {
    at_key(whole, key, &read.path)
        .cloned()
        .and_then(|value| read.conversion.apply(value))
}

fn same_as(read: &HostRead, whole: &Value, value: &Value) -> Vec<String> {
    let own = key_at(read);
    read.keys
        .iter()
        .enumerate()
        .filter(|(at, _)| u32::try_from(*at).ok() != Some(own))
        .filter(|(at, _)| {
            u32::try_from(*at)
                .ok()
                .and_then(|at| read_at(read, whole, at))
                .as_ref()
                == Some(value)
        })
        .map(|(_, key)| key.clone())
        .collect()
}

fn of_day(time: &NextTime) -> i64 {
    i64::from(time.hour)
        .saturating_mul(HOUR)
        .saturating_add(i64::from(time.minute).saturating_mul(MINUTE))
}

fn next_at(now: Moment, time: &NextTime) -> Moment {
    next_of_day(now, of_day(time))
}

fn when(at: Moment) -> String {
    let day = at.0.checked_div_euclid(DAY).unwrap_or(0);
    let of_day = at.0.checked_rem_euclid(DAY).unwrap_or(0);
    let hour = of_day.checked_div(HOUR).unwrap_or(0);
    let minute = of_day
        .checked_rem(HOUR)
        .and_then(|rest| rest.checked_div(MINUTE))
        .unwrap_or(0);
    format!("day {day}, {hour:02}:{minute:02}")
}

fn length(ms: i64) -> String {
    const UNITS: [(i64, &str); 4] = [(DAY, "d"), (HOUR, "h"), (MINUTE, "m"), (1_000, "s")];
    for (unit, word) in UNITS {
        if ms != 0 && ms.checked_rem(unit) == Some(0) {
            return format!("{}{word}", ms.checked_div(unit).unwrap_or(0));
        }
    }
    format!("{ms}ms")
}

fn listed(names: &[String]) -> String {
    names
        .iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shown {
    Number(String),
    Bool(bool),
    Text(String),
    None,
    Enum(String),
    Duration(i64),
    Moment(i64),
    List(Vec<Shown>),
    Shape { name: String, fields: Vec<(String, Shown)> },
    TaggedEnum { name: String, variant: String, values: Vec<Shown> },
    Map(Vec<(String, Shown)>),
    Unfit,
}

impl Shown {
    fn written(plain: &Plain) -> Shown {
        match plain {
            Plain::Bool(value) => Shown::Bool(*value),
            Plain::Number(number) => Shown::Number(number.get().to_string()),
            Plain::Text(text) => Shown::Text(text.clone()),
            Plain::Duration(length) => Shown::Duration(*length),
            Plain::Case(name) => Shown::Enum(name.clone()),
            Plain::None => Shown::None,
            Plain::List(items) => Shown::List(items.iter().map(Shown::written).collect()),
            Plain::Fields(fields) => Shown::Shape {
                name: "?".to_owned(),
                fields: fields
                    .iter()
                    .map(|(name, value)| (name.clone(), Shown::written(value)))
                    .collect(),
            },
        }
    }

    fn of(plan: &Plan, ty: TypeId, shapes: &[ShapeName], value: &Value) -> Shown {
        let tables = plan.tables();
        let Some(kind) = tables.types.get(ty.index()) else {
            return Shown::Unfit;
        };
        match (kind, value) {
            (TypeKind::Optional(_), Value::None) => Shown::None,
            (TypeKind::Optional(inner), Value::Some(value)) => Shown::of(plan, *inner, shapes, value),
            (TypeKind::Number, Value::Number(number)) => Shown::Number(number.get().to_string()),
            (TypeKind::Boolean, Value::Bool(value)) => Shown::Bool(*value),
            (TypeKind::Text, Value::Text(text)) => Shown::Text(text.clone()),
            (TypeKind::Duration, Value::Duration(length)) => Shown::Duration(*length),
            (TypeKind::Moment, Value::Moment(at)) => Shown::Moment(*at),
            (TypeKind::Enum { .. }, Value::Text(word)) if tables.fits(value, ty) => {
                Shown::Enum(word.clone())
            }
            (TypeKind::List(item), Value::List(items)) => {
                Shown::List(items.iter().map(|value| Shown::of(plan, *item, shapes, value)).collect())
            }
            (TypeKind::Shape { fields, .. }, Value::Record(values))
                if values.len() == fields.len as usize =>
            {
                let name = shapes
                    .iter()
                    .find(|shape| shape.ty == ty)
                    .map_or_else(|| "?".to_owned(), |shape| shape.name.clone());
                let fields = fields
                    .iter()
                    .zip(values)
                    .map(|(field, value)| match tables.fields.get(field.index()) {
                        Some(row) => (named(plan, row.name), Shown::of(plan, row.ty, shapes, value)),
                        None => ("?".to_owned(), Shown::Unfit),
                    })
                    .collect();
                Shown::Shape { name, fields }
            }
            (TypeKind::TaggedEnum { variants }, Value::Record(values)) => {
                let Some(Value::Text(tag)) = values.first() else {
                    return Shown::Unfit;
                };
                let Some(vrow) = variants
                    .iter()
                    .filter_map(|vid| tables.variants.get(vid.index()))
                    .find(|v| named(plan, v.name) == *tag)
                else {
                    return Shown::Unfit;
                };
                if values.len() != 1usize.saturating_add(vrow.fields.len as usize) {
                    return Shown::Unfit;
                }
                let name = shapes
                    .iter()
                    .find(|shape| shape.ty == ty)
                    .map_or_else(|| "?".to_owned(), |shape| shape.name.clone());
                let payload = vrow
                    .fields
                    .iter()
                    .zip(values.iter().skip(1))
                    .map(|(fid, val)| match tables.variant_fields.get(fid.index()) {
                        Some(frow) => Shown::of(plan, frow.ty, shapes, val),
                        None => Shown::Unfit,
                    })
                    .collect();
                Shown::TaggedEnum { name, variant: tag.clone(), values: payload }
            }
            (TypeKind::Map { key, value: of }, Value::Record(values)) => {
                let Some(keys) = tables.map_keys(*key) else {
                    return Shown::Unfit;
                };
                if values.len() != keys.len() {
                    return Shown::Unfit;
                }
                let held = keys
                    .into_iter()
                    .zip(values)
                    .map(|(key, value)| (key.to_owned(), Shown::of(plan, *of, shapes, value)))
                    .collect();
                Shown::Map(held)
            }
            _ => Shown::Unfit,
        }
    }
}

fn joined_shown<'v>(
    values: impl Iterator<Item = (Option<&'v str>, &'v Shown)>,
    between: &str,
) -> String {
    values
        .map(|(name, value)| match name {
            Some(name) => format!("{name}{between}{value}"),
            None => value.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl fmt::Display for Shown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Shown::Number(number) => write!(f, "{number}"),
            Shown::Bool(value) => write!(f, "{value}"),
            Shown::Text(text) => {
                write!(f, "{}", primer_compile::quoted_text(text).unwrap_or_else(|| format!("\"{text}\"")))
            }
            Shown::None => write!(f, "none"),
            Shown::Enum(name) => {
                write!(f, "{}", primer_compile::quoted_text(name).unwrap_or_else(|| format!("\"{name}\"")))
            }
            Shown::Duration(ms) => write!(f, "{}", length(*ms)),
            Shown::Moment(at) => write!(f, "{}", when(Moment(*at))),
            Shown::List(items) => {
                write!(f, "[{}]", joined_shown(items.iter().map(|item| (None, item)), ""))
            }
            Shown::Shape { name, fields } => write!(
                f,
                "{name}({})",
                joined_shown(fields.iter().map(|(field, value)| (Some(field.as_str()), value)), "=")
            ),
            Shown::TaggedEnum { name, variant, values } => {
                if values.is_empty() {
                    write!(f, "{name}.{variant}")
                } else {
                    write!(
                        f,
                        "{name}.{variant}({})",
                        joined_shown(values.iter().map(|value| (None, value)), "")
                    )
                }
            }
            Shown::Map(held) => write!(
                f,
                "{{{}}}",
                joined_shown(held.iter().map(|(key, value)| (Some(key.as_str()), value)), ": ")
            ),
            Shown::Unfit => write!(f, "a value that does not fit its type"),
        }
    }
}

fn stated_shown(
    plan: &Plan,
    ext: ExternId,
    parameter: &str,
    path: &[String],
    stated: &Stated,
    shapes: &[ShapeName],
) -> Shown {
    let rows = stated.rows.clone().unwrap_or_else(|| rows_of(plan, ext));
    rows.into_iter()
        .filter_map(|row| {
            let (_, ty) = extern_params(plan, row)
                .into_iter()
                .find(|(name, _)| name == parameter)?;
            let ty = shape_type_within(plan, ty, path)?;
            Some(Shown::of(
                plan,
                ty,
                shapes,
                &plan.tables().taken_as(ty, &stated.plain)?,
            ))
        })
        .next()
        .unwrap_or_else(|| Shown::written(&stated.plain))
}

fn expected_text(plan: &Plan, act: Option<&Act>) -> String {
    let tables = plan.tables();
    let name = |id: Option<StrId>| id.map_or_else(|| "?".to_owned(), |id| named(plan, id));
    match act {
        Some(Act::ExpectRoute(Some(route))) => format!(
            "the route on top is `{}`",
            name(tables.routes.get(route.index()).map(|row| row.name))
        ),
        Some(Act::ExpectRoute(None)) | Some(Act::ExpectEntry(None)) => {
            "nothing is showing".to_owned()
        }
        Some(Act::ExpectEntry(Some(route))) => format!(
            "the route on top is `{}`",
            name(tables.stack_routes.get(route.index()).map(|row| row.name))
        ),
        Some(Act::ExpectOwed(action)) => format!(
            "the Experience owes `{}`",
            name(tables.actions.get(action.index()).map(|row| row.name))
        ),
        Some(Act::ExpectHeld(Place::Client)) => "an Experience is open on this device".to_owned(),
        Some(Act::ExpectHeld(Place::Server)) => {
            "no Experience is open on any of the person's devices, and the server has it".to_owned()
        }
        Some(Act::ExpectEnded) => "the Experience has ended".to_owned(),
        Some(Act::ExpectState { read, equal, value, ty, shapes, .. }) => {
            let shown = Shown::of(plan, *ty, shapes, value);
            let read = spelled_state(read, read.path.len());
            if *equal {
                format!("`{read}` is {shown}")
            } else {
                format!("`{read}` is not {shown}")
            }
        }
        Some(Act::ExpectStateIs { read, variant, .. }) => {
            let read = spelled_state(read, read.path.len());
            format!("`{read}` is case `{variant}`")
        }
        Some(Act::ExpectConstant { name, path, equal, expected, ty, shapes, .. }) => {
            let mut written = name.clone();
            for part in path {
                match part {
                    ReadPart::Field { name, .. } => written.push_str(&format!(".{name}")),
                    ReadPart::Key { name, .. } => written.push_str(&format!("[{name}]")),
                    ReadPart::Item(at) => written.push_str(&format!("[{at}]")),
                }
            }
            let shown = Shown::of(plan, *ty, shapes, expected);
            if *equal {
                format!("`{written}` is {shown}")
            } else {
                format!("`{written}` is not {shown}")
            }
        }
        Some(Act::ExpectConstantRead { name, is, not })
        | Some(Act::ExpectRead { name, is, not, .. }) => {
            let asked = match is {
                ReadIs::Pending => "pending",
                ReadIs::Failed => "failed",
                ReadIs::Current => "current",
            };
            format!("`{}{asked}({name})` holds", if *not { "not " } else { "" })
        }
        Some(Act::ExpectSaved { name, equal, value, ty, shapes, .. }) => {
            let shown = Shown::of(plan, *ty, shapes, value);
            if *equal {
                format!("the server has {shown} for `{name}`")
            } else {
                format!("the server does not have {shown} for `{name}`")
            }
        }
        Some(Act::ExpectSavedIs { name, variant, .. }) => {
            format!("the server has case `{variant}` for `{name}`")
        }
        Some(Act::ExpectAsked { name, failed, not, .. }) => {
            let asked = if *failed { "failed" } else { "pending" };
            format!("`{}{asked}({name})` holds", if *not { "not " } else { "" })
        }
        Some(
            Act::Tap(element)
            | Act::TapTwice(element)
            | Act::Press(element)
            | Act::Focus(element)
            | Act::Blur(element)
            | Act::SwipeElement { element, .. }
            | Act::Flick { element, .. }
            | Act::Scroll { element, .. }
            | Act::ScrollTo { element, .. }
            | Act::Drag { element, .. }
            | Act::Type { element, .. }
            | Act::Slide { element, .. }
            | Act::Select { element, .. },
        ) => format!("an element with id `{}` that takes a tap, on the route on top", element.id),
        Some(Act::PressKey(key)) => format!("press key `{key}`"),
        Some(Act::ExpectFocused(Some(element))) => format!("`{}` is focused", element.id),
        Some(Act::ExpectFocused(None)) => "nothing is focused".to_owned(),
        Some(Act::ExpectText { element, words }) => {
            format!("`{}` says {}", element.id, Shown::Text(words.clone()))
        }
        Some(Act::ExpectHas(element)) => format!("`{}` is there", element.id),
        Some(Act::ExpectMissing(element)) => format!("`{}` is not there", element.id),
        Some(Act::ExpectSent { send, fields, shapes }) => {
            let send_name = extern_name(plan, *send);
            if fields.is_empty() {
                format!("one send of `{send_name}`")
            } else {
                let shown: Vec<(String, Shown)> = fields
                    .iter()
                    .map(|field| {
                        let s = match &field.value {
                            Compare::Written(value) => {
                                written_type(plan, *send, &field.parameter, &field.path, value)
                                    .map_or(Shown::Unfit, |ty| Shown::of(plan, ty, shapes, value))
                            }
                            Compare::Stated(stated) => {
                                stated_shown(plan, *send, &field.parameter, &field.path, stated, shapes)
                            }
                            Compare::Answer(_) => Shown::Unfit,
                        };
                        (sent_spelled(field), s)
                    })
                    .collect();
                format!(
                    "one send of `{send_name}` with {}",
                    joined_shown(shown.iter().map(|(k, v)| (Some(k.as_str()), v)), " = ")
                )
            }
        }
        Some(Act::ExpectNotSent { send, .. }) => format!("no send of `{}`", extern_name(plan, *send)),
        Some(Act::ExpectCalled { ext, fields, shapes }) => {
            let ext_name = extern_name(plan, *ext);
            if fields.is_empty() {
                format!("one call of `{ext_name}`")
            } else {
                let params: Vec<String> = fields
                    .iter()
                    .map(|CalledValue { parameter, path, value }| {
                        let spelled = core::iter::once(parameter.as_str())
                            .chain(path.iter().map(String::as_str))
                            .collect::<Vec<_>>()
                            .join(".");
                        match value {
                            Compare::Written(value) => {
                                let s = written_type(plan, *ext, parameter, path, value)
                                    .map_or(Shown::Unfit, |ty| Shown::of(plan, ty, shapes, value));
                                format!("{spelled} = {s}")
                            }
                            Compare::Stated(stated) => {
                                let s = stated_shown(plan, *ext, parameter, path, stated, shapes);
                                format!("{spelled} = {s}")
                            }
                            Compare::Answer(read) => format!("{spelled} = {}", read.spelled),
                        }
                    })
                    .collect();
                format!("one call of `{ext_name}` with {}", params.join(", "))
            }
        }
        Some(Act::ExpectNotCalled { ext, .. }) => format!("no call of `{}`", extern_name(plan, *ext)),
        Some(Act::ExpectHaptic { preset, intensity }) => match intensity {
            Some(level) => format!("one `{preset}` haptic with intensity={level}"),
            None => format!("one `{preset}` haptic"),
        },
        Some(Act::ExpectNotHaptic { preset: Some(preset) }) => {
            format!("no `{preset}` haptic")
        }
        Some(Act::ExpectNotHaptic { preset: None }) => "no haptic".to_owned(),
        Some(Act::ExpectStatusBar(want)) => format!("status-bar is {:?}", want.as_str()),
        Some(Act::ExpectHomeBar(want)) => format!("home-bar is {:?}", want.as_str()),
        Some(Act::Reply { ext, .. } | Act::Fail { ext, .. }) => {
            format!("a send of `{}` out, to answer", extern_name(plan, *ext))
        }
        Some(Act::ClockTo(_) | Act::ClockBy(_)) => {
            "the clock moves on, delivering each wake on the way".to_owned()
        }
        _ => "the machine takes the step in".to_owned(),
    }
}

fn describe_declined(plan: &Plan, trigger: &Trigger, side: Side, why: Declined) -> String {
    let on = match trigger {
        Trigger::Event { name, .. } => format!("`on {name}`"),
        Trigger::Fact { fact, .. } => format!(
            "what starts as `{}` becomes true",
            plan.tables()
                .facts
                .get(fact.index())
                .map_or_else(|| "?".to_owned(), |row| named(plan, row.name))
        ),
        Trigger::Api { .. } | Trigger::Rest => "what starts on an API request".to_owned(),
    };
    let other = match side {
        Side::Client => "server",
        Side::Server => "client",
    };
    let reason = match why {
        Declined::Counts => "the person's counts do not fit the plan".to_owned(),
        Declined::NotItsTrigger => "it does not start on this".to_owned(),
        Declined::OtherSide => format!("it starts on the `{other}`, and this came on the `{}`", side.name()),
        Declined::Known => "what the host knows does not fit what the program reads".to_owned(),
        Declined::Fields => "the event's values are not the ones its action takes".to_owned(),
        Declined::If => "the plan's condition on its start is false".to_owned(),
        Declined::IfTrips => "the plan's condition on its start could not be worked out".to_owned(),
        Declined::Once => "it is `once`, and it has started before".to_owned(),
        Declined::TooSoon => "it started too recently to start again".to_owned(),
        Declined::Open => "another Experience is open".to_owned(),
        Declined::NotHere => "the person is not in the app".to_owned(),
        Declined::NotClear => "something else is showing".to_owned(),
        Declined::Full => "the person's counts have no room for another start".to_owned(),
        Declined::Unmade => "its state's starting values cannot be worked out".to_owned(),
        Declined::Rest => "no task's `when` came true".to_owned(),
    };
    format!("{on} did not begin: {reason}")
}

fn describe_ending(ending: &Ending) -> String {
    match ending {
        Ending::Exited => "the Experience has ended: it exited".to_owned(),
        Ending::Finished => "the Experience has ended: nothing was left to do".to_owned(),
        Ending::Unstarted => "no Experience has started: nothing starts on what this test gave".to_owned(),
        Ending::Fault(code) => format!("the Experience has ended on the fault `{}`", code.as_str()),
        Ending::Answered(_) => "the call has ended: it answered".to_owned(),
        Ending::Failed(failed) => {
            format!("the call has ended: a call it made failed with `{}`", failed.code.name())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Since {
    Start,
    Line { file: String, line: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum MadeKey {
    Send((Option<String>, Place, String)),
    Call((Option<String>, Place, String)),
    HapticAny,
    HapticPreset(String),
}

#[derive(Clone, Debug)]
pub(crate) struct HapticMade {
    preset: String,
    intensity: f32,
}

#[derive(Clone, Default)]
struct Looked {
    from: Vec<(MadeKey, usize, Since)>,
}

impl Looked {
    fn since_at(&mut self, made: MadeKey, next: usize, at: Since) -> (usize, Since) {
        let looked = self
            .from
            .iter()
            .find(|(named, ..)| *named == made)
            .map_or((0, Since::Start), |(_, from, since)| (*from, since.clone()));
        match self.from.iter_mut().find(|(named, ..)| *named == made) {
            Some(kept) => *kept = (made, next, at),
            None => self.from.push((made, next, at)),
        }
        looked
    }

    fn peek(&self, made: &MadeKey) -> (usize, Since) {
        self.from
            .iter()
            .find(|(named, ..)| named == made)
            .map_or((0, Since::Start), |(_, from, since)| (*from, since.clone()))
    }

    fn advance(&mut self, made: MadeKey, next: usize, at: Since) {
        match self.from.iter_mut().find(|(named, ..)| *named == made) {
            Some(kept) => *kept = (made, next, at),
            None => self.from.push((made, next, at)),
        }
    }
}

#[derive(Clone)]
pub(crate) struct NextTimes {
    rows: Vec<(primer_plan::ResourceId, NextTime, Moment)>,
}

impl NextTimes {
    fn at_start(test: &CompiledTest) -> Self {
        let rows = test
            .times
            .iter()
            .map(|time| (time.row, *time, next_at(Moment(0), time)))
            .collect();
        Self { rows }
    }

    fn initial_items(&self) -> Vec<KnownItem> {
        self.rows
            .iter()
            .map(|(resource, _, at)| KnownItem::Resource {
                resource: *resource,
                state: ResourceState::Ready(Value::Moment(at.0)),
                changed: Moment(0),
            })
            .collect()
    }

    fn last_change(&self, clock: Moment, stop: Moment) -> Option<Moment> {
        let before = Moment(stop.0.saturating_sub(1));
        self.rows
            .iter()
            .filter_map(|(_, time, held)| {
                let answer = next_at(before, time);
                (answer != *held).then(|| Moment(answer.0.saturating_sub(DAY)))
            })
            .filter(|at| *at > clock && *at < stop)
            .min()
    }

    fn answer_at(&mut self, at: Moment) -> Vec<KnownItem> {
        let mut changed = Vec::new();
        for (resource, time, held) in &mut self.rows {
            let now = next_at(at, time);
            if now != *held {
                *held = now;
                changed.push(KnownItem::Resource {
                    resource: *resource,
                    state: ResourceState::Ready(Value::Moment(now.0)),
                    changed: at,
                });
            }
        }
        changed
    }

    fn items_at(&self, at: Moment) -> Vec<KnownItem> {
        self.rows
            .iter()
            .map(|(resource, time, _)| KnownItem::Resource {
                resource: *resource,
                state: ResourceState::Ready(Value::Moment(next_at(at, time).0)),
                changed: at,
            })
            .collect()
    }
}

enum ReachResult {
    Value(Value),
    NoneAt(usize),
    PastEnd { at: usize, items: usize },
    Gone,
}

type ArtboardVisibilityIndex<'a> = (
    &'a [Step],
    std::collections::BTreeMap<u64, &'a crate::Made>,
    std::collections::BTreeMap<u64, Vec<&'a crate::Made>>,
);

struct TopScreenVisibility<'a> {
    artboards: Vec<ArtboardVisibilityIndex<'a>>,
    hidden_engine_paths: Vec<Vec<Step>>,
}

impl<'a> TopScreenVisibility<'a> {
    fn build(
        session: &'a StandaloneSession<'_>,
        top_instance: Instance,
        scene: &'a crate::Scene,
        components: &[(Vec<Step>, ComponentId)],
    ) -> Self {
        const PROP_DISPLAY: u16 = 61000;
        const PROP_VISIBILITY: u16 = 61109;

        let mut artboards: Vec<ArtboardVisibilityIndex<'a>> = Vec::new();
        for made in &scene.made {
            if !session.engine.live(top_instance, &made.at) {
                continue;
            }
            let at = made.at.as_slice();
            let entry = match artboards.iter().position(|(p, _, _)| *p == at) {
                Some(idx) => artboards.get_mut(idx),
                None => {
                    artboards.push((
                        at,
                        std::collections::BTreeMap::new(),
                        std::collections::BTreeMap::new(),
                    ));
                    artboards.last_mut()
                }
            };
            if let Some((_, by_id, css_children)) = entry {
                by_id.insert(made.id, made);
                if let Some(parent) = made.parent
                    && made
                        .properties
                        .iter()
                        .any(|(prop, _)| *prop == PROP_DISPLAY || *prop == PROP_VISIBILITY)
                {
                    css_children.entry(parent).or_default().push(made);
                }
            }
        }

        let mut vis = Self {
            artboards,
            hidden_engine_paths: Vec::new(),
        };
        let tables = session.plan.tables();
        for (path, _comp) in components {
            for prefix_len in 0..path.len() {
                let Some(parent_path) = path.get(..prefix_len) else {
                    continue;
                };
                let Some(step) = path.get(prefix_len) else {
                    continue;
                };
                if is_placed_step(tables, step) {
                    continue;
                }
                let Some(region) = tables.regions.get(step.region.index()) else {
                    continue;
                };
                if !vis.object_visually_visible(
                    session,
                    top_instance,
                    parent_path,
                    region.component,
                    region.object,
                ) {
                    let phys = physical_path(tables, path);
                    if !vis.hidden_engine_paths.contains(&phys) {
                        vis.hidden_engine_paths.push(phys);
                    }
                    break;
                }
            }
        }
        vis
    }

    fn is_made_visible(&self, at: &[Step], id: u64) -> bool {
        const PROP_OPACITY: u16 = 18;
        const PROP_DISPLAY: u16 = 61000;
        const PROP_VISIBILITY: u16 = 61109;

        let Some((_, by_id, css_children)) = self.artboards.iter().find(|(p, _, _)| *p == at)
        else {
            return false;
        };
        let mut cur = Some(id);
        let mut seen_visibility: Option<u32> = None;
        let mut depth = 0usize;
        while let Some(node_id) = cur {
            if depth >= 128 {
                break;
            }
            depth = depth.saturating_add(1);
            let Some(node) = by_id.get(&node_id) else {
                break;
            };
            for &(prop, ref val) in &node.properties {
                if prop == PROP_OPACITY && matches!(val, CommandValue::Number(v) if *v <= 0.0) {
                    return false;
                }
                if prop == PROP_DISPLAY
                    && matches!(val, CommandValue::Unsigned(d) if *d == primer_plan::property::look::DISPLAY_NONE)
                {
                    return false;
                }
                if seen_visibility.is_none()
                    && prop == PROP_VISIBILITY
                    && let CommandValue::Unsigned(v) = val
                {
                    seen_visibility = Some(*v);
                }
            }
            if let Some(styles) = css_children.get(&node_id) {
                for style in styles {
                    for &(prop, ref val) in &style.properties {
                        if prop == PROP_DISPLAY
                            && matches!(val, CommandValue::Unsigned(d) if *d == primer_plan::property::look::DISPLAY_NONE)
                        {
                            return false;
                        }
                        if seen_visibility.is_none()
                            && prop == PROP_VISIBILITY
                            && let CommandValue::Unsigned(v) = val
                        {
                            seen_visibility = Some(*v);
                        }
                    }
                }
            }
            if seen_visibility == Some(primer_plan::property::look::HIDDEN) {
                return false;
            }
            cur = node.parent;
        }
        true
    }

    fn object_visually_visible(
        &self,
        session: &StandaloneSession<'_>,
        top_instance: Instance,
        path: &[Step],
        comp: ComponentId,
        object: ObjectId,
    ) -> bool {
        let tables = session.plan.tables();
        let Some((el_id, pos)) = session.plan.made_object(comp, object) else {
            return true;
        };
        let Some((_, state)) = node_at(session.view(), top_instance, path) else {
            return false;
        };
        let first = if let Some(before) = session.plan.instance_place(el_id) {
            state.made_with.and_then(|base| base.checked_add(before))
        } else if let Some((arm, before)) = session.plan.element_place(el_id) {
            tables.arms.get(arm.index()).and_then(|arm_row| {
                let region_row = tables.regions.get(arm_row.region.index())?;
                let comp_row = tables.components.get(comp.index())?;
                let reg_offset =
                    usize::try_from(arm_row.region.0.checked_sub(comp_row.regions.start)?).ok()?;
                let arm_pos = arm.0.checked_sub(region_row.arms.start)?;
                if state.showing.get(reg_offset).copied().flatten() != Some(arm_pos) {
                    return None;
                }
                state
                    .made
                    .get(reg_offset)
                    .copied()
                    .flatten()?
                    .checked_add(before)
            })
        } else {
            None
        };
        let Some(made_id) = first.and_then(|base| base.checked_add(u64::from(pos))) else {
            return true;
        };
        let engine_path = physical_path(tables, path);
        self.is_made_visible(&engine_path, made_id)
    }

    fn artboard_is_visible(&self, at: &[Step]) -> bool {
        !self.hidden_engine_paths.iter().any(|hidden| {
            at.len() >= hidden.len() && at.get(..hidden.len()) == Some(hidden.as_slice())
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum RetriggerAction {
    Tap(Element),
    TypeEnter(Element),
    TypeText { element: Element, text: String },
    Select { element: Element, value: String },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveControlCandidate {
    pub(crate) id: String,
    pub(crate) selector: String,
    pub(crate) scoped_selector: Option<String>,
    pub(crate) instance: Instance,
    pub(crate) path: Vec<Step>,
    pub(crate) component: ComponentId,
    pub(crate) object: ObjectId,
    pub(crate) is_swipe_control: bool,
    pub(crate) is_overlay_child: bool,
    pub(crate) label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct MountedOverlay {
    instance: Instance,
    path: Vec<Step>,
    component: ComponentId,
    object: ObjectId,
    anchor: ObjectId,
    trap_focus: bool,
    dismiss: Option<HandlerId>,
    trigger_focus: Option<(Instance, Vec<Step>, ComponentId, ObjectId)>,
    anchor_live: bool,
    unmount_dismissed: bool,
}

#[derive(Clone)]
pub(crate) struct StandaloneSession<'a> {
    pub(crate) plan: &'a Plan,
    names: &'a SceneNames,
    device: Device<Known>,
    held_answers: MachineHeld,
    pub(crate) engine: Engine,
    clock: Moment,
    online: bool,
    connection: Option<primer_plan::ResourceId>,
    pub(crate) environment: Environment,
    settings: TestSettings,
    not_begun: Vec<(Trigger, Side, Declined)>,
    pub(crate) sends_made: Vec<Sent>,
    pub(crate) calls_made: Vec<(usize, ExternId, Vec<Value>)>,
    pub(crate) call_args: std::collections::BTreeMap<u64, Vec<Value>>,
    /// Every dispatched `Effect::Call` in chronological order, paired with
    /// whether it was a declarative retry attempt (`retry_attempts > 0`) at
    /// the instant it was emitted.
    pub(crate) dispatched_calls: Vec<(nux_machine::Id, bool)>,
    pub(crate) haptics_made: Vec<HapticMade>,
    pub(crate) asks: Vec<(nux_machine::CallId, ExternId)>,
    step_seq: usize,
    last_step_declined: Option<Vec<String>>,
    /// Tracks the latest 0-based snap index for uncontrolled snapped `<scroll>`
    /// containers (when `index=` is not bound) during deterministic test runs.
    scroll_snap_indices: Vec<((Instance, Vec<Step>, ObjectId), u32)>,
    /// Optional explicit capability override configured by `provide ...` steps.
    provided_capabilities: Option<std::collections::BTreeSet<String>>,
    /// Reasons an event or task could not start due to `provide` restrictions
    /// (reported if a later `expect` asserts the Experience started).
    provided_declined: Vec<String>,
    /// Canonical capability names required by each root `on` hearing (by host
    /// event name), from `CompiledTest::hearing_needs`.
    hearing_needs: &'a [(String, Vec<String>)],
    /// Canonical capability names required by each root `task` (by task name),
    /// from `CompiledTest::task_needs`.
    task_needs: &'a [(String, Vec<String>)],
    /// Canonical capability names required by each root `action` (by action
    /// name), from `CompiledTest::action_needs`.
    action_needs: &'a [(String, Vec<String>)],
    /// Currently focused control instance on the top presented screen.
    focused: Option<(Instance, Vec<Step>, ComponentId, ObjectId)>,
    /// Last observed `focus=` binding boolean for each live control instance.
    focus_bindings_seen: Vec<((Instance, Vec<Step>, ComponentId, ObjectId), bool)>,
    /// Mounted `autofocus=true` control instances already honored once.
    autofocus_seen: Vec<(Instance, Vec<Step>, ComponentId, ObjectId)>,
    /// Live mounted `overlay` instances with saved trigger focus for Escape/close restoration.
    mounted_overlays: Vec<MountedOverlay>,
    /// Whether the most recent `sync_focus_and_overlays` call applied an explicit declarative
    /// `focus=` or `autofocus=true` decision.
    last_focus_explicitly_set: bool,
    /// Re-entrancy guard while settling overlay unmount dismissals.
    syncing_overlays: bool,
}

impl<'a> StandaloneSession<'a> {
    fn new(plan: &'a Plan, names: &'a SceneNames, test: &'a CompiledTest) -> Option<Self> {
        let known = Known::start(plan.tables())?;
        let counts = nux_machine::Counts::new(plan);
        let marks = Marks::new(plan);
        let mut device = Device::new(known, counts, marks);
        device.set_open(true);
        let mut environment = Environment::default();
        if let Some(env) = environment_of(&environment, &test.settings) {
            environment = env;
        }
        let mut held_answers = MachineHeld::default();
        for answered in &test.answers {
            if let HostRow::Read(read) = answered.row {
                held_answers.answers.push(HeldAnswer {
                    read,
                    value: answered.value.clone(),
                });
            }
        }
        Some(Self {
            plan,
            names,
            device,
            held_answers,
            engine: Engine::default().with_uses(plan.tables()),
            clock: Moment(0),
            online: true,
            connection: test.connection,
            environment,
            settings: test.settings,
            not_begun: Vec::new(),
            sends_made: Vec::new(),
            calls_made: Vec::new(),
            call_args: std::collections::BTreeMap::new(),
            dispatched_calls: Vec::new(),
            haptics_made: Vec::new(),
            asks: Vec::new(),
            step_seq: 0,
            last_step_declined: None,
            scroll_snap_indices: Vec::new(),
            provided_capabilities: None,
            provided_declined: Vec::new(),
            hearing_needs: &test.hearing_needs,
            task_needs: &test.task_needs,
            action_needs: &test.action_needs,
            focused: None,
            focus_bindings_seen: Vec::new(),
            autofocus_seen: Vec::new(),
            mounted_overlays: Vec::new(),
            last_focus_explicitly_set: false,
            syncing_overlays: false,
        })
    }

    fn hearing_required(&self, host: &str) -> &'a [String] {
        self.hearing_needs
            .iter()
            .find(|(name, _)| name == host)
            .map_or(&[], |(_, caps)| caps.as_slice())
    }

    fn task_required(&self, name: &str) -> &'a [String] {
        self.task_needs
            .iter()
            .find(|(task, _)| task == name)
            .map_or(&[], |(_, caps)| caps.as_slice())
    }

    fn action_required(&self, name: &str) -> &'a [String] {
        self.action_needs
            .iter()
            .find(|(action, _)| action == name)
            .map_or(&[], |(_, caps)| caps.as_slice())
    }

    fn missing_provided(&self, required: &[String]) -> Vec<String> {
        let Some(caps) = &self.provided_capabilities else {
            return Vec::new();
        };
        required
            .iter()
            .filter(|cap| !caps.contains(cap.as_str()))
            .cloned()
            .collect()
    }

    fn capability_gate(&self) -> Option<CapabilityGate> {
        self.provided_capabilities.as_ref()?;
        let t = self.plan.tables();
        let mut task_can_arm = Vec::with_capacity(t.tasks.len());
        let mut task_can_run = Vec::with_capacity(t.tasks.len());
        for row in &t.tasks {
            let task_name = t.string(row.name).unwrap_or("");
            let missing = self.missing_provided(self.task_required(task_name));
            let can_run = missing.is_empty();
            let can_arm = can_run || (row.within.is_some() && missing.as_slice() == ["ui"]);
            task_can_arm.push(can_arm);
            task_can_run.push(can_run);
        }
        let mut action_allowed = Vec::with_capacity(t.actions.len());
        for row in &t.actions {
            let action_name = t.string(row.name).unwrap_or("");
            let missing = self.missing_provided(self.action_required(action_name));
            action_allowed.push(missing.is_empty());
        }
        Some(CapabilityGate {
            task_can_arm,
            task_can_run,
            action_allowed,
        })
    }

    fn has_eligible_non_ui_rest_task(&self) -> bool {
        let Some(gate) = self.capability_gate() else {
            return false;
        };
        let t = self.plan.tables();
        t.tasks.iter().enumerate().any(|(idx, row)| {
            let task_id = primer_plan::TaskId(u32::try_from(idx).unwrap_or(u32::MAX));
            let starts_client = row
                .starts
                .and_then(|e| t.entries.get(e.index()))
                .is_some_and(|e| e.starts == Place::Client);
            let task_name = t.string(row.name).unwrap_or("");
            let needs_ui = self.task_required(task_name).iter().any(|c| c == "ui");
            starts_client && !needs_ui && gate.task_can_arm(task_id)
        })
    }

    pub(crate) fn record(&self) -> Option<&Record> {
        self.device.alive.copy.as_ref()
    }

    pub(crate) fn view(&self) -> &View {
        &self.device.alive.view
    }

    fn started(&self) -> bool {
        self.record().is_some_and(|r| r.entry().is_some())
    }

    pub(crate) fn ended(&self) -> Option<Ending> {
        self.record().and_then(Record::ended)
    }

    pub(crate) fn clock(&self) -> Moment {
        self.clock
    }

    pub(crate) fn has_live_overlay(&self) -> bool {
        self.mounted_overlays.iter().any(|m| m.anchor_live)
    }

    pub(crate) fn live_overlay_count(&self) -> usize {
        self.mounted_overlays.iter().filter(|m| m.anchor_live).count()
    }

    pub(crate) fn entry_point_name(&self) -> String {
        let Some(entry_id) = self.record().and_then(Record::entry) else {
            return "unknown".to_owned();
        };
        let t = self.plan.tables();
        let Some(row) = t.entries.get(entry_id.index()) else {
            return "unknown".to_owned();
        };
        match row.on {
            primer_plan::On::Event(name) => t.string(name).unwrap_or("event").to_owned(),
            primer_plan::On::Becomes(fact) => {
                let name = t
                    .facts
                    .get(fact.index())
                    .and_then(|f| t.string(f.name))
                    .unwrap_or("fact");
                format!("becomes:{name}")
            }
            primer_plan::On::BecomesNot(fact) => {
                let name = t
                    .facts
                    .get(fact.index())
                    .and_then(|f| t.string(f.name))
                    .unwrap_or("fact");
                format!("becomes_not:{name}")
            }
            primer_plan::On::Api => "api".to_owned(),
            primer_plan::On::Rest(Some(task_id)) => {
                let name = t
                    .tasks
                    .get(task_id.index())
                    .and_then(|task| t.string(task.name))
                    .unwrap_or("task");
                format!("rest:{name}")
            }
            primer_plan::On::Rest(None) => "rest".to_owned(),
        }
    }

    pub(crate) fn stack_routes(&self) -> Vec<String> {
        let Some(record) = self.record() else {
            return Vec::new();
        };
        record
            .stack()
            .iter()
            .filter_map(|on| self.route_shown(on.shown).map(|(route, _, _)| route))
            .collect()
    }

    fn on_top(&self) -> Option<(Instance, Option<ComponentId>)> {
        let stack = self.record()?.stack();
        let top = stack.last()?;
        Some((top.instance, self.component_shown(top.shown)))
    }

    fn top_route(&self) -> Option<String> {
        let stack = self.record()?.stack();
        let top = stack.last()?;
        self.route_shown(top.shown).map(|(route, _, _)| route)
    }

    fn component_shown(&self, shown: MachineShown) -> Option<ComponentId> {
        let t = self.plan.tables();
        match shown {
            MachineShown::Route(route) => t.routes.get(route.index()).map(|row| row.component),
            MachineShown::Entry(route) => t.stack_routes.get(route.index()).map(|row| row.component),
        }
    }

    fn route_shown(&self, shown: MachineShown) -> Option<(String, Presentation, Swipe)> {
        let t = self.plan.tables();
        match shown {
            MachineShown::Route(route) => {
                let row = t.routes.get(route.index())?;
                Some((named(self.plan, row.name), Presentation::Sheet, Swipe::Unsaid))
            }
            MachineShown::Entry(route) => {
                let row = t.stack_routes.get(route.index())?;
                Some((named(self.plan, row.name), row.presentation, row.swipe))
            }
        }
    }

    fn component_name(&self, comp: ComponentId) -> String {
        self.plan
            .tables()
            .components
            .get(comp.index())
            .map_or_else(|| "?".to_owned(), |row| named(self.plan, row.name))
    }

    fn owed_names(&self) -> Vec<String> {
        let Some(record) = self.record() else {
            return Vec::new();
        };
        let t = self.plan.tables();
        let action_name = |rows: Option<(primer_plan::ActionId, Option<primer_plan::ActionId>)>| {
            rows.and_then(|(action, _)| t.actions.get(action.index()))
                .and_then(|a| t.string(a.name))
                .unwrap_or("?")
                .to_owned()
        };
        let owed = record.owed();
        owed.entry
            .iter()
            .map(|item| action_name(item.rows(t, record.entry())))
            .chain(
                owed.tasks
                    .iter()
                    .map(|item| action_name(item.rows(t))),
            )
            .chain(
                t.tasks
                    .iter()
                    .zip(record.tasks())
                    .filter(|(_, task)| matches!(task.state, nux_machine::TaskState::Due { .. }))
                    .map(|(row, _)| action_name(Some((row.action, None)))),
            )
            .collect()
    }

    fn no_experience_lines(&self) -> Vec<String> {
        if self.not_begun.is_empty() && self.provided_declined.is_empty() {
            vec!["no Experience has started: nothing starts on what this test gave".to_owned()]
        } else {
            core::iter::once("no Experience has started".to_owned())
                .chain(
                    self.not_begun
                        .iter()
                        .map(|(trigger, side, why)| describe_declined(self.plan, trigger, *side, *why)),
                )
                .chain(self.provided_declined.iter().cloned())
                .collect()
        }
    }

    fn event_envelope(&self, kind: EventKind) -> Option<Event> {
        let record = self.record()?;
        Some(Event {
            now: self.clock,
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        })
    }

    fn apply_step_effects(&mut self, effects: &[Effect], count_notes: bool) -> Result<(), Vec<String>> {
        self.step_seq = self.step_seq.saturating_add(1);
        if count_notes
            && let Some(entry) = self.device.alive.copy.as_ref().and_then(Record::entry)
        {
            for effect in effects {
                if let Effect::Note { kind, .. } = effect
                    && let Some(after) = noted(self.plan, &self.device.disk.counts, entry, *kind, self.clock)
                {
                    self.device.disk.counts = after;
                }
            }
        }
        let t = self.plan.tables();
        for effect in effects {
            if let Effect::Call { id, ext, arguments, .. } = effect {
                self.calls_made.push((self.step_seq, *ext, arguments.clone()));
                self.call_args.insert(id.counter, arguments.clone());
                let is_retry = self
                    .device
                    .alive
                    .copy
                    .as_ref()
                    .is_some_and(|rec| {
                        rec.reads()
                            .iter()
                            .any(|read| read.out == Some(*id) && read.retry_attempts > 0)
                    });
                self.dispatched_calls.push((*id, is_retry));
                if t.externs.get(ext.index()).is_some_and(|row| row.source) {
                    self.asks.push((*id, *ext));
                }
            }
            if let Effect::Haptic { preset, intensity } = effect {
                self.haptics_made.push(HapticMade {
                    preset: preset.as_str().to_owned(),
                    intensity: *intensity,
                });
            }
        }
        if let Some(copy) = self.device.alive.copy.as_ref() {
            for sent in copy.sends() {
                self.sends_made.push(sent.clone());
            }
        }
        self.device.after_step_standalone();
        self.engine
            .apply(effects)
            .map_err(|why| vec![format!("the engine refused a write: {why}")])?;
        self.engine.follow(&self.device.alive.view);
        Ok(())
    }

    fn deliver(&mut self, event: Event) -> Result<Vec<Effect>, Vec<String>> {
        let mut effects = self.deliver_once(event)?;
        self.auto_settle_presentations(&mut effects)?;
        self.sync_focus_and_overlays(&mut effects)?;
        Ok(effects)
    }

    fn live_top_components(&self) -> Option<(Instance, Vec<(Vec<Step>, ComponentId)>)> {
        let Some((instance, Some(top_comp))) = self.on_top() else {
            return None;
        };
        let tables = self.plan.tables();
        let mut out = vec![(Vec::new(), top_comp)];
        if let Some(held) = self.view().of(instance) {
            let mut slot_comps: Vec<Option<(ComponentId, Option<u32>)>> = Vec::with_capacity(held.nested.len());
            let mut node_live: Vec<bool> = Vec::with_capacity(held.nested.len());
            for (idx, entry) in held.nested.iter().enumerate() {
                let parent_slot = entry.parent.and_then(|p| slot_comps.get(p as usize).copied().flatten());
                let parent_is_live = entry.parent.is_none_or(|p| node_live.get(p as usize).copied().unwrap_or(false));
                let step_live = if !parent_is_live {
                    false
                } else {
                    match &entry.step.key {
                        Key::Row(_) => true,
                        Key::Arm(arm) => {
                            let parent_state = match entry.parent {
                                None => held.state.as_ref(),
                                Some(p) => held.nested.get(p as usize).map(|n| &n.state),
                            };
                            tables.regions.get(entry.step.region.index()).is_some_and(|region| {
                                if matches!(region.kind, primer_plan::RegionKind::Use | primer_plan::RegionKind::Children) {
                                    true
                                } else {
                                    tables
                                        .components
                                        .get(region.component.index())
                                        .and_then(|c| entry.step.region.0.checked_sub(c.regions.start))
                                        .and_then(|off| usize::try_from(off).ok())
                                        .and_then(|off| parent_state?.showing.get(off).copied().flatten())
                                        == Some(*arm)
                                }
                            })
                        }
                    }
                };
                node_live.push(step_live);
                let resolved = tables.regions.get(entry.step.region.index()).and_then(|region| {
                    if region.kind == primer_plan::RegionKind::Children {
                        let (slot_comp, caller) = parent_slot?;
                        let next_slot = caller.and_then(|c| slot_comps.get(c as usize).copied().flatten());
                        Some((slot_comp, next_slot))
                    } else {
                        let arm = match entry.step.key {
                            Key::Arm(arm) => region.arms.nth(arm)?,
                            Key::Row(_) => region.arms.nth(0)?,
                        };
                        let arm_row = tables.arms.get(arm.index())?;
                        let primer_plan::Shows::Component { component, .. } = arm_row.shows else {
                            return None;
                        };
                        let next_slot = arm_row.slot.map(|fill| (fill.component, entry.parent));
                        Some((component, next_slot))
                    }
                });
                slot_comps.push(resolved.and_then(|(_, slot)| slot));
                if !step_live {
                    continue;
                }
                let Some((comp, _)) = resolved else {
                    continue;
                };
                let mut path = Vec::new();
                let mut cur = Some(idx);
                while let Some(pos) = cur {
                    let Some(node) = held.nested.get(pos) else {
                        break;
                    };
                    path.push(node.step.clone());
                    cur = node.parent.map(|p| p as usize);
                }
                path.reverse();
                out.push((path, comp));
            }
        }
        Some((instance, out))
    }

    fn object_live_in(
        &self,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        object: ObjectId,
    ) -> bool {
        self.object_live_in_view(self.view(), instance, path, component, object)
    }

    fn object_live_in_view(
        &self,
        view: &View,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        mut object: ObjectId,
    ) -> bool {
        let t = self.plan.tables();
        let Some(comp) = t.components.get(component.index()) else {
            return false;
        };
        let Some((_, state)) = node_at(view, instance, path) else {
            return false;
        };
        let mut depth = 0usize;
        while object != ObjectId(0) && depth < 64 {
            depth = depth.saturating_add(1);
            let direct_arm = (comp.regions.start..comp.regions.end().unwrap_or(comp.regions.start)).find_map(|reg_raw| {
                let reg = t.regions.get(usize::try_from(reg_raw).ok()?)?;
                (reg.arms.start..reg.arms.end().unwrap_or(reg.arms.start)).find_map(|arm_raw| {
                    let arm_row = t.arms.get(usize::try_from(arm_raw).ok()?)?;
                    matches!(arm_row.shows, primer_plan::Shows::Object(o) if o == object)
                        .then_some((primer_plan::ArmId(arm_raw), arm_row))
                })
            });
            let arm_hit = direct_arm
                .or_else(|| {
                    let oa = t
                        .object_arms
                        .iter()
                        .find(|oa| oa.component == component && oa.object == object)?;
                    let arm_row = t.arms.get(oa.arm.index())?;
                    Some((oa.arm, arm_row))
                })
                .or_else(|| {
                    let (el_id, _) = self.plan.made_object(component, object)?;
                    let (arm_id, _) = self.plan.element_place(el_id)?;
                    let arm_row = t.arms.get(arm_id.index())?;
                    Some((arm_id, arm_row))
                });
            let Some((arm_id, arm_row)) = arm_hit else {
                return true;
            };
            let Some(region) = t.regions.get(arm_row.region.index()) else {
                return false;
            };
            let Some(arm_pos) = arm_id.0.checked_sub(region.arms.start) else {
                return false;
            };
            let Some(reg_pos) = arm_row
                .region
                .0
                .checked_sub(comp.regions.start)
                .and_then(|p| usize::try_from(p).ok())
            else {
                return false;
            };
            if state.showing.get(reg_pos).copied().flatten() != Some(arm_pos) {
                return false;
            }
            object = region.object;
        }
        true
    }

    fn control_is_focusable(&self, component: ComponentId, object: ObjectId) -> bool {
        let t = self.plan.tables();
        if t.islands.iter().any(|i| i.component == component && i.object == object) {
            return true;
        }
        if let Some((el_id, pos)) = self.plan.made_object(component, object)
            && let Some(el) = t.elements.get(el_id.index())
            && let Some(consts) = t.constants_of(el.objects.start.saturating_add(pos))
        {
            return consts.iter().any(|c| {
                c.property == primer_plan::property::app_keys::PROP_CONTROL_FOCUSABLE
                    && matches!(c.value, primer_plan::EngineValue::Bool(true))
            });
        }
        false
    }

    fn control_is_disabled(
        &self,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        object: ObjectId,
    ) -> bool {
        if matches!(
            self.written_binding_in(instance, path, component, object, primer_plan::DISABLED_KEY),
            Some(Value::Bool(true))
        ) || matches!(
            self.written_binding_in(
                instance,
                path,
                component,
                object,
                primer_plan::property::words::CONTROL_DISABLED,
            ),
            Some(Value::Bool(true))
        ) {
            return true;
        }
        // Static `disabled=true` on custom controls (such as default `button`) is stored
        // in the element's `SemanticData` (`kind == 668`) via `stateFlags` (`988`, bit `1 << 6`)
        // or `isDisabled` (`1002`, `Bool(true)`).
        const TYPE_SEMANTIC_DATA: u16 = 668;
        const PROP_SEMANTIC_STATE_FLAGS: u16 = 988;
        const STATE_BIT_DISABLED: u32 = 1 << 6;
        const PROP_SEMANTIC_IS_DISABLED: u16 = 1002;
        let t = self.plan.tables();
        if let Some((el_id, _)) = self.plan.made_object(component, object)
            && let Some(objs) = t.element_objects_of(el_id)
        {
            for (pos, obj) in objs.iter().enumerate() {
                if obj.kind != TYPE_SEMANTIC_DATA {
                    continue;
                }
                let Some(el) = t.elements.get(el_id.index()) else {
                    break;
                };
                if let Ok(off) = u32::try_from(pos)
                    && let Some(consts) = t.constants_of(el.objects.start.saturating_add(off))
                    && consts.iter().any(|c| {
                        (c.property == PROP_SEMANTIC_IS_DISABLED
                            && matches!(c.value, primer_plan::EngineValue::Bool(true)))
                            || (c.property == PROP_SEMANTIC_STATE_FLAGS
                                && matches!(c.value, primer_plan::EngineValue::Unsigned(flags) if (flags & STATE_BIT_DISABLED) != 0))
                    })
                {
                    return true;
                }
            }
        }
        false
    }

    /// Evaluates whether the active top screen is usable after a silent
    /// `resource` read failure: distinguishes fallback UI, transient startup
    /// waits with another live call still pending, and blocking states (empty
    /// stack with nothing else pending, completely empty visible text, or all
    /// live visible interactive controls disabled).
    pub(crate) fn read_screen_state(&self) -> ReadScreenState {
        const PROP_COLOR_VALUE: u16 = 37; // SolidColorBase::colorValuePropertyKey
        const PROP_TEXT_RUN_TEXT: u16 = 268; // TextValueRunBase::textPropertyKey
        const PROP_TEXT_RUN_STYLE_ID: u16 = 272; // TextValueRunBase::styleIdPropertyKey
        const PROP_TEXT_INPUT_TEXT: u16 = 817; // TextInputBase::textPropertyKey
        const INTERACTIVE_EVENTS: &[&str] = &[
            TAP,
            CHANGE,
            SUBMIT,
            "swiperight",
            "swipeleft",
            "swipeup",
            "swipedown",
            primer_plan::DISMISS_EVENT,
        ];

        if self.ended().is_some() {
            return ReadScreenState::FallbackVisible;
        }
        let Some((top_instance, components)) = self.live_top_components() else {
            // An empty navigation stack while other live startup reads/mutations
            // are still pending (e.g. waiting on `photosStatus()` before routing
            // while an unrelated `product()` read fails) is a transient startup
            // wait, not a stranded blocking failure. Check live record slots
            // (`r.out.is_some()`) rather than `self.asks` so canceled reads do
            // not suppress genuine blocking warnings.
            let has_other_pending = self.record().is_some_and(|rec| {
                rec.reads().iter().any(|r| r.out.is_some())
                    || rec.mutations().iter().any(|m| !m.out.is_empty())
            });
            return if has_other_pending {
                ReadScreenState::TransientStartupWait
            } else {
                ReadScreenState::Blocking("no active screen on the stack")
            };
        };
        let Some(scene) = self.engine.scene(top_instance) else {
            return ReadScreenState::Blocking("no visible text on the active screen");
        };

        let tables = self.plan.tables();
        let vis = TopScreenVisibility::build(self, top_instance, scene, &components);

        // Returns `false` when a `TextValueRun` references a style whose solid
        // paint fill is fully transparent (`alpha == 0`, e.g. `color=#00000000`).
        let text_paint_is_visible = |at: &[Step], made: &crate::Made| -> bool {
            let style_id = made.properties.iter().find_map(|(prop, val)| {
                if *prop != PROP_TEXT_RUN_STYLE_ID {
                    return None;
                }
                match val {
                    CommandValue::Id(id) => Some(*id),
                    CommandValue::Unsigned(id) => Some(u64::from(*id)),
                    _ => None,
                }
            });
            let Some(style_id) = style_id else {
                return true;
            };
            let Some((_, by_id, _)) = vis.artboards.iter().find(|(p, _, _)| *p == at) else {
                return true;
            };
            let mut found_color = false;
            let mut any_opaque = false;
            for node in by_id.values() {
                let under_style = node
                    .parent
                    .and_then(|fill_id| by_id.get(&fill_id))
                    .is_some_and(|fill| fill.parent == Some(style_id));
                if !under_style {
                    continue;
                }
                for &(prop, ref val) in &node.properties {
                    if prop == PROP_COLOR_VALUE
                        && let CommandValue::Color(argb) = val
                    {
                        found_color = true;
                        if (argb >> 24) & 0xff != 0 {
                            any_opaque = true;
                        }
                    }
                }
            }
            !found_color || any_opaque
        };

        let has_visible_text = scene.made.iter().any(|made| {
            self.engine.live(top_instance, &made.at)
                && vis.artboard_is_visible(&made.at)
                && made.properties.iter().any(|(prop, val)| {
                    (*prop == PROP_TEXT_RUN_TEXT || *prop == PROP_TEXT_INPUT_TEXT)
                        && matches!(val, CommandValue::Text(s) if !s.trim().is_empty())
                })
                && vis.is_made_visible(&made.at, made.id)
                && text_paint_is_visible(&made.at, made)
        });
        if !has_visible_text {
            return ReadScreenState::Blocking("no visible text on the active screen");
        }

        let mut total_controls = 0usize;
        let mut disabled_controls = 0usize;
        for (path, comp) in &components {
            let engine_path = physical_path(tables, path);
            if !vis.artboard_is_visible(&engine_path) {
                continue;
            }
            let mut objects: std::collections::BTreeSet<ObjectId> = std::collections::BTreeSet::new();
            for island in &tables.islands {
                if island.component == *comp
                    && self.object_live_in(top_instance, path, *comp, island.object)
                    && vis.object_visually_visible(self, top_instance, path, *comp, island.object)
                {
                    objects.insert(island.object);
                }
            }
            for handler in &tables.handlers {
                if handler.component == *comp
                    && tables
                        .string(handler.event)
                        .is_some_and(|ev| INTERACTIVE_EVENTS.contains(&ev))
                    && self.object_live_in(top_instance, path, *comp, handler.object)
                    && vis.object_visually_visible(self, top_instance, path, *comp, handler.object)
                {
                    objects.insert(handler.object);
                }
            }
            for object in objects {
                total_controls = total_controls.saturating_add(1);
                if self.control_is_disabled(top_instance, path, *comp, object) {
                    disabled_controls = disabled_controls.saturating_add(1);
                }
            }
        }
        if total_controls > 0 && disabled_controls == total_controls {
            return ReadScreenState::Blocking(
                "all interactive controls on the active screen are disabled",
            );
        }
        ReadScreenState::FallbackVisible
    }

    fn fire_object_handler(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        event_name: &str,
        values: Vec<Value>,
    ) -> Result<bool, Vec<String>> {
        let t = self.plan.tables();
        let Some(handler_idx) = t.handlers.iter().position(|h| {
            h.component == component && h.object == object && t.string(h.event) == Some(event_name)
        }) else {
            return Ok(false);
        };
        let Ok(hid) = u32::try_from(handler_idx).map(HandlerId) else {
            return Ok(false);
        };
        if let Some(event) = self.event_envelope(EventKind::Scene {
            instance,
            path,
            heard: Heard::Handler(hid),
            values,
        }) {
            self.deliver(event)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn sync_focus_and_overlays(&mut self, effects: &mut Vec<Effect>) -> Result<(), Vec<String>> {
        if self.syncing_overlays {
            return Ok(());
        }
        self.syncing_overlays = true;
        let res = self.sync_focus_and_overlays_inner(effects);
        self.syncing_overlays = false;
        res
    }

    fn object_is_descendant_of(
        &self,
        component: ComponentId,
        object: ObjectId,
        ancestor: ObjectId,
    ) -> bool {
        if object == ancestor {
            return true;
        }
        let t = self.plan.tables();
        let Some((target_el, target_pos)) = self.plan.made_object(component, ancestor) else {
            return false;
        };
        let mut cur_obj = Some(object);
        let mut cur_el_pos: Option<(primer_plan::ElementId, u32)> = None;
        for _ in 0..128 {
            if let Some(oid) = cur_obj.take() {
                if oid == ancestor {
                    return true;
                }
                if let Some((el_id, pos)) = self.plan.made_object(component, oid) {
                    cur_el_pos = Some((el_id, pos));
                } else {
                    let Some(comp) = t.components.get(component.index()) else {
                        return false;
                    };
                    let direct_arm = (comp.regions.start..comp.regions.end().unwrap_or(comp.regions.start))
                        .find_map(|reg_raw| {
                            let reg = t.regions.get(usize::try_from(reg_raw).ok()?)?;
                            (reg.arms.start..reg.arms.end().unwrap_or(reg.arms.start)).find_map(|arm_raw| {
                                let arm_row = t.arms.get(usize::try_from(arm_raw).ok()?)?;
                                matches!(arm_row.shows, primer_plan::Shows::Object(o) if o == oid)
                                    .then_some(arm_row)
                            })
                        });
                    let arm_row = direct_arm.or_else(|| {
                        let oa = t
                            .object_arms
                            .iter()
                            .find(|oa| oa.component == component && oa.object == oid)?;
                        t.arms.get(oa.arm.index())
                    });
                    let Some(arm_row) = arm_row else {
                        return false;
                    };
                    let Some(region) = t.regions.get(arm_row.region.index()) else {
                        return false;
                    };
                    if region.object == ObjectId(0) {
                        return false;
                    }
                    cur_obj = Some(region.object);
                    continue;
                }
            }
            let Some((el_id, pos)) = cur_el_pos.take() else {
                return false;
            };
            if el_id == target_el && pos == target_pos {
                return true;
            }
            let Some(objs) = t.element_objects_of(el_id) else {
                return false;
            };
            let Some(obj_row) = objs.get(pos as usize) else {
                return false;
            };
            if obj_row.object == Some(ancestor) {
                return true;
            }
            if let Some(parent_pos) = obj_row.parent {
                cur_el_pos = Some((el_id, parent_pos));
                continue;
            }
            let Some(el_row) = t.elements.get(el_id.index()) else {
                return false;
            };
            match el_row.at {
                primer_plan::ElementAt::Under { element, position } => {
                    cur_el_pos = Some((element, position));
                }
                primer_plan::ElementAt::Arm(arm_id) => {
                    let Some(arm_row) = t.arms.get(arm_id.index()) else {
                        return false;
                    };
                    let Some(region) = t.regions.get(arm_row.region.index()) else {
                        return false;
                    };
                    if region.object == ObjectId(0) {
                        return false;
                    }
                    cur_obj = Some(region.object);
                }
                primer_plan::ElementAt::Instance { holder, .. } => {
                    if holder == ObjectId(0) {
                        return false;
                    }
                    cur_obj = Some(holder);
                }
            }
        }
        false
    }

    fn control_within_overlay(
        &self,
        control: &(Instance, Vec<Step>, ComponentId, ObjectId),
        ov: &MountedOverlay,
    ) -> bool {
        let (ci, cp, cc, co) = control;
        if *ci != ov.instance || cp.len() < ov.path.len() || !cp.starts_with(&ov.path) {
            return false;
        }
        if cp.len() == ov.path.len() {
            return *cc == ov.component && self.object_is_descendant_of(ov.component, *co, ov.object);
        }
        let Some(step) = cp.get(ov.path.len()) else {
            return false;
        };
        let Some(region) = self.plan.tables().regions.get(step.region.index()) else {
            return false;
        };
        region.component == ov.component && self.object_is_descendant_of(ov.component, region.object, ov.object)
    }

    fn control_under_hidden_overlay(
        &self,
        control: &(Instance, Vec<Step>, ComponentId, ObjectId),
    ) -> bool {
        self.mounted_overlays
            .iter()
            .any(|m| !m.anchor_live && self.control_within_overlay(control, m))
    }

    fn first_focusable_in_overlay(
        &self,
        instance: Instance,
        live_comps: &[(Vec<Step>, ComponentId)],
        ov: &MountedOverlay,
    ) -> Option<(Instance, Vec<Step>, ComponentId, ObjectId)> {
        let t = self.plan.tables();
        for (path, comp) in live_comps {
            if path.len() < ov.path.len() || !path.starts_with(&ov.path) {
                continue;
            }
            if path.len() == ov.path.len() && *comp != ov.component {
                continue;
            }
            if path.len() > ov.path.len() {
                let Some(step) = path.get(ov.path.len()) else {
                    continue;
                };
                let Some(region) = t.regions.get(step.region.index()) else {
                    continue;
                };
                if region.component != ov.component
                    || !self.object_is_descendant_of(ov.component, region.object, ov.object)
                {
                    continue;
                }
            }
            for (el_idx, el) in t.elements.iter().enumerate() {
                if el.component != *comp {
                    continue;
                }
                let Ok(el_raw) = u32::try_from(el_idx) else {
                    continue;
                };
                let Some(objs) = t.element_objects_of(primer_plan::ElementId(el_raw)) else {
                    continue;
                };
                for obj_row in objs {
                    let Some(oid) = obj_row.object else {
                        continue;
                    };
                    if oid == ov.object && path == &ov.path {
                        continue;
                    }
                    let candidate = (instance, path.clone(), *comp, oid);
                    if self.control_within_overlay(&candidate, ov)
                        && !self.control_under_hidden_overlay(&candidate)
                        && self.control_is_focusable(*comp, oid)
                        && self.object_live_in(instance, path, *comp, oid)
                        && !self.control_is_disabled(instance, path, *comp, oid)
                    {
                        return Some(candidate);
                    }
                }
            }
            for island in t.islands.iter().filter(|i| i.component == *comp) {
                let candidate = (instance, path.clone(), *comp, island.object);
                if self.control_within_overlay(&candidate, ov)
                    && !self.control_under_hidden_overlay(&candidate)
                    && self.object_live_in(instance, path, *comp, island.object)
                    && !self.control_is_disabled(instance, path, *comp, island.object)
                {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn overlay_restore_target_within(
        &self,
        ov: &MountedOverlay,
        instance: Instance,
        live_comps: &[(Vec<Step>, ComponentId)],
        active_trap: Option<&MountedOverlay>,
    ) -> Option<(Instance, Vec<Step>, ComponentId, ObjectId)> {
        let eligible = |cand: &(Instance, Vec<Step>, ComponentId, ObjectId)| {
            cand.0 == instance
                && live_comps.iter().any(|(p, c)| *p == cand.1 && *c == cand.2)
                && !self.control_under_hidden_overlay(cand)
                && self.object_live_in(cand.0, &cand.1, cand.2, cand.3)
                && !self.control_is_disabled(cand.0, &cand.1, cand.2, cand.3)
                && active_trap.is_none_or(|trap| self.control_within_overlay(cand, trap))
        };
        if self.control_is_focusable(ov.component, ov.anchor) {
            let anchor = (ov.instance, ov.path.clone(), ov.component, ov.anchor);
            if eligible(&anchor) {
                return Some(anchor);
            }
        }
        ov.trigger_focus.clone().filter(|cand| eligible(cand))
    }

    fn sync_focus_and_overlays_inner(&mut self, effects: &mut Vec<Effect>) -> Result<(), Vec<String>> {
        const MAX_OVERLAY_SETTLE_ITERS: usize = 8;
        let mut focus_explicitly_set = false;
        self.last_focus_explicitly_set = false;
        for _ in 0..MAX_OVERLAY_SETTLE_ITERS {
            let Some((instance, live_comps)) = self.live_top_components() else {
                self.focused = None;
                self.focus_bindings_seen.clear();
                self.autofocus_seen.clear();
                self.mounted_overlays.clear();
                return Ok(());
            };
            let t = self.plan.tables();

            let mut active_overlay_keys: Vec<(Instance, Vec<Step>, ComponentId, ObjectId)> = Vec::new();
            let mut pending_unmount_dismiss: Vec<(Instance, Vec<Step>, HandlerId)> = Vec::new();
            for (path, comp) in &live_comps {
                for ov in t.overlays.iter().filter(|ov| ov.component == *comp) {
                    if !self.object_live_in(instance, path, *comp, ov.object) {
                        continue;
                    }
                    let key = (instance, path.clone(), *comp, ov.object);
                    active_overlay_keys.push(key);
                    let anchor_live = self.object_live_in(instance, path, *comp, ov.anchor);
                    if let Some(existing) = self.mounted_overlays.iter_mut().find(|m| {
                        m.instance == instance && m.path == *path && m.component == *comp && m.object == ov.object
                    }) {
                        existing.anchor_live = anchor_live;
                        if anchor_live {
                            existing.unmount_dismissed = false;
                        } else if !existing.unmount_dismissed {
                            existing.unmount_dismissed = true;
                            if let Some(h) = existing.dismiss {
                                pending_unmount_dismiss.push((instance, path.clone(), h));
                            }
                        }
                    } else {
                        let trigger_focus = self.focused.clone();
                        let unmount_dismissed = !anchor_live;
                        if !anchor_live && let Some(h) = ov.dismiss {
                            pending_unmount_dismiss.push((instance, path.clone(), h));
                        }
                        self.mounted_overlays.push(MountedOverlay {
                            instance,
                            path: path.clone(),
                            component: *comp,
                            object: ov.object,
                            anchor: ov.anchor,
                            trap_focus: ov.trap_focus,
                            dismiss: ov.dismiss,
                            trigger_focus,
                            anchor_live,
                            unmount_dismissed,
                        });
                    }
                }
            }
            let mut departing_overlays: Vec<MountedOverlay> = Vec::new();
            self.mounted_overlays.retain(|m| {
                let keep = active_overlay_keys
                    .iter()
                    .any(|(i, p, c, o)| *i == m.instance && *p == m.path && *c == m.component && *o == m.object);
                if !keep {
                    departing_overlays.push(m.clone());
                }
                keep
            });

            // Validate existing focus before applying mount-only `autofocus=true`
            // so a newly mounted screen's autofocus field can claim focus cleanly,
            // and capture trigger restoration for any departing overlay on the
            // active top screen.
            if let Some(focused) = self.focused.clone() {
                let (fi, fp, fc, fo) = &focused;
                let still_live = *fi == instance
                    && live_comps.iter().any(|(p, c)| p == fp && c == fc)
                    && !self.control_under_hidden_overlay(&focused)
                    && self.object_live_in(*fi, fp, *fc, *fo)
                    && !self.control_is_disabled(*fi, fp, *fc, *fo);
                if !still_live {
                    self.focused = None;
                    focus_explicitly_set = false;
                }
            }
            let active_trap = self
                .mounted_overlays
                .iter()
                .rev()
                .find(|m| m.instance == instance && m.anchor_live && m.trap_focus)
                .cloned();
            let any_departed_on_instance = departing_overlays.iter().any(|ov| ov.instance == instance);
            let pending_overlay_restore = departing_overlays
                .iter()
                .rev()
                .filter(|ov| ov.instance == instance)
                .find_map(|ov| {
                    self.overlay_restore_target_within(ov, instance, &live_comps, active_trap.as_ref())
                });

            let mut live_focus_bindings: Vec<((Instance, Vec<Step>, ComponentId, ObjectId), bool)> = Vec::new();
            for (path, comp) in &live_comps {
                if let Some(bindings) = t.bindings_of(*comp) {
                    for row in bindings {
                        if t.string(row.key) != Some(primer_plan::FOCUS_KEY) {
                            continue;
                        }
                        if !self.control_is_focusable(*comp, row.object) {
                            continue;
                        }
                        if !self.object_live_in(instance, path, *comp, row.object) {
                            continue;
                        }
                        if let Some(Value::Bool(desired)) =
                            self.written_binding_in(instance, path, *comp, row.object, primer_plan::FOCUS_KEY)
                        {
                            live_focus_bindings.push(((instance, path.clone(), *comp, row.object), desired));
                        }
                    }
                }
            }
            self.focus_bindings_seen.retain(|(k, _)| {
                live_focus_bindings.iter().any(|(lk, _)| lk == k)
            });
            for (key, desired) in &live_focus_bindings {
                let prev = self
                    .focus_bindings_seen
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|(_, v)| *v);
                if (prev.is_none() || prev == Some(false)) && *desired {
                    if !self.control_is_disabled(key.0, &key.1, key.2, key.3) {
                        self.focused = Some(key.clone());
                        focus_explicitly_set = true;
                    }
                } else if prev == Some(true) && !*desired && self.focused.as_ref() == Some(key) {
                    self.focused = None;
                    focus_explicitly_set = true;
                }
                if let Some((_, slot)) = self.focus_bindings_seen.iter_mut().find(|(k, _)| k == key) {
                    *slot = *desired;
                } else {
                    self.focus_bindings_seen.push((key.clone(), *desired));
                }
            }

            let mut live_autofocus: Vec<(Instance, Vec<Step>, ComponentId, ObjectId)> = Vec::new();
            for (path, comp) in &live_comps {
                for island in t.islands.iter().filter(|i| i.component == *comp && i.autofocus) {
                    if self.object_live_in(instance, path, *comp, island.object) {
                        live_autofocus.push((instance, path.clone(), *comp, island.object));
                    }
                }
            }
            self.autofocus_seen.retain(|k| live_autofocus.contains(k));
            for key in live_autofocus {
                if !self.autofocus_seen.contains(&key) {
                    self.autofocus_seen.push(key.clone());
                    if self.focused.is_none() && !self.control_is_disabled(key.0, &key.1, key.2, key.3) {
                        self.focused = Some(key);
                        focus_explicitly_set = true;
                    }
                }
            }

            if !focus_explicitly_set {
                if let Some(restore) = pending_overlay_restore {
                    self.focused = Some(restore);
                } else if any_departed_on_instance
                    && let Some(trap) = active_trap.as_ref()
                    && self
                        .focused
                        .as_ref()
                        .is_none_or(|f| !self.control_within_overlay(f, trap))
                {
                    self.focused = self.first_focusable_in_overlay(instance, &live_comps, trap);
                }
            }
            self.last_focus_explicitly_set = focus_explicitly_set;

            if pending_unmount_dismiss.is_empty() {
                break;
            }
            for (inst, path, h) in pending_unmount_dismiss {
                if let Some(event) = self.event_envelope(EventKind::Scene {
                    instance: inst,
                    path,
                    heard: Heard::Handler(h),
                    values: Vec::new(),
                }) {
                    let more = self.deliver_once(event)?;
                    effects.extend(more);
                    self.auto_settle_presentations(effects)?;
                }
            }
        }
        Ok(())
    }

    fn deliver_once(&mut self, event: Event) -> Result<Vec<Effect>, Vec<String>> {
        let Some(copy) = self.device.alive.copy.take() else {
            return Err(vec!["the Experience is not open on this device".to_owned()]);
        };
        let before_saved: Option<Saved> = (copy.entry().is_some() && copy.ended().is_none()).then(|| copy.save());
        let replied_call = match &event.kind {
            EventKind::Reply { call, .. } => Some(*call),
            _ => None,
        };
        let kind_for_check = event.kind.clone();
        let gate = self.capability_gate();
        let view = core::mem::take(&mut self.device.alive.view);
        let result = step_with_gate(self.plan, copy, view, event, gate.as_ref());
        let unchanged = before_saved.as_ref().is_some_and(|before| *before == result.record.save());
        if unchanged && let Some(before) = before_saved.as_ref() {
            let refused = match &kind_for_check {
                EventKind::Reply { call, .. } => {
                    before.mutations.iter().any(|held| held.out.iter().any(|out| out.id == *call))
                        || before.reads.iter().any(|held| held.out == Some(*call))
                }
                EventKind::Known { items } => {
                    let mut learned = before.known.clone();
                    for item in items {
                        learned.learn(item.clone());
                    }
                    learned != before.known
                }
                _ => false,
            };
            if refused {
                self.last_step_declined = Some(vec![
                    "the machine took nothing from it: the Experience was left as it came".to_owned(),
                ]);
            }
        }
        self.device.alive.copy = Some(result.record);
        self.device.alive.view = result.view;
        if let Some(call) = replied_call
            && self
                .record()
                .is_none_or(|r| !r.reads().iter().any(|read| read.out == Some(call)))
        {
            self.asks.retain(|(id, _)| *id != call);
        }
        self.apply_step_effects(&result.effects, true)?;
        Ok(result.effects)
    }

    /// Deterministically settle every newly presented live router stack entry
    /// in strict bottom-to-top order after a step so `.test.pr` files observe
    /// `e.presented == true` and `presentationend=` without wall-clock delays.
    /// The initial unsettled stack (up to `MAX_PRESENTED = 32` entries from a
    /// deep `open(...)`) settles in full, while recursively created entries
    /// pushed/replaced by `presentationend=` actions are bounded by
    /// `MAX_PRESENTATION_END_CHAIN` so cycles fail cleanly.
    fn auto_settle_presentations(&mut self, effects: &mut Vec<Effect>) -> Result<(), Vec<String>> {
        const MAX_PRESENTATION_END_CHAIN: usize = 16;
        let next_unsettled = |record: &Record| -> Option<Instance> {
            record.stack().into_iter().find_map(|on| {
                matches!(on.shown, nux_machine::Shown::Entry(_))
                    .then_some(on.instance)
                    .filter(|inst| !record.is_presentation_settled(*inst))
            })
        };
        let initial_unsettled: Vec<Instance> = self
            .record()
            .filter(|r| r.ended().is_none())
            .map(|r| {
                r.stack()
                    .into_iter()
                    .filter_map(|on| {
                        matches!(on.shown, nux_machine::Shown::Entry(_))
                            .then_some(on.instance)
                            .filter(|inst| !r.is_presentation_settled(*inst))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let max_total = initial_unsettled.len().saturating_add(MAX_PRESENTATION_END_CHAIN);
        let mut chain_steps: usize = 0;
        for _ in 0..max_total {
            let Some(record) = self.record() else {
                return Ok(());
            };
            if record.ended().is_some() {
                return Ok(());
            }
            let Some(instance) = next_unsettled(record) else {
                return Ok(());
            };
            if !initial_unsettled.contains(&instance) {
                chain_steps = chain_steps.saturating_add(1);
                if chain_steps > MAX_PRESENTATION_END_CHAIN {
                    return Err(vec![format!(
                        "`presentationend=` exceeded the {MAX_PRESENTATION_END_CHAIN}-step presentation settlement chain limit"
                    )]);
                }
            }
            let Some(ev) = self.event_envelope(EventKind::PresentationEnd { instance }) else {
                return Ok(());
            };
            let settled_effects = self.deliver_once(ev)?;
            effects.extend(settled_effects);
        }
        if let Some(record) = self.record()
            && record.ended().is_none()
            && next_unsettled(record).is_some()
        {
            return Err(vec![format!(
                "`presentationend=` exceeded the {MAX_PRESENTATION_END_CHAIN}-step presentation settlement chain limit"
            )]);
        }
        Ok(())
    }

    fn apply_device_answer(&mut self, row: HostRow, value: &Value) -> bool {
        let HostRow::Resource(res_id) = row else {
            return false;
        };
        if Some(res_id) != self.connection {
            return false;
        }
        let t = self.plan.tables();
        if let Some(resource) = t.resources.get(res_id.index())
            && let Some(TypeKind::Shape { fields, .. }) = t.type_kind(resource.ty)
            && let Value::Record(vals) = value
        {
            for (field_id, val) in fields.iter().zip(vals.iter()) {
                let Some(field) = t.fields.get(field_id.index()) else {
                    continue;
                };
                match (t.string(field.name), val) {
                    (Some(device_resource::PLATFORM), Value::Text(s)) if !s.is_empty() => {
                        self.environment.platform = s.to_string();
                    }
                    (Some(device_resource::SUPPORTS_HAPTICS), Value::Bool(b)) => {
                        self.environment.supports_haptics = *b;
                    }
                    _ => {}
                }
            }
            if !self.device.running() {
                self.device.alive.view.environment = self.environment.clone();
            }
        }
        true
    }

    fn update_device_resource(&mut self) -> Result<(), Vec<String>> {
        self.update_device_resource_with_rest(true)
    }

    fn update_device_resource_with_rest(&mut self, try_rest: bool) -> Result<(), Vec<String>> {
        let Some(row) = self.connection else {
            return Ok(());
        };
        let t = self.plan.tables();
        let Some(resource) = t.resources.get(row.index()) else {
            return Ok(());
        };
        let says = device_resource::DeviceSays {
            online: self.online,
            reduce_motion: self.environment.reduce_motion,
            platform: self.environment.platform.clone(),
            supports_haptics: self.environment.supports_haptics,
        };
        let Some(value) = device_resource::value(t, resource.ty, says) else {
            return Ok(());
        };
        let item = KnownItem::Resource {
            resource: row,
            state: ResourceState::Ready(value),
            changed: self.clock,
        };
        self.device.learns_connection(item.clone());
        if self.device.running() && (self.device.is_open() || self.provided_capabilities.is_some())
        {
            if let Some(event) = self.event_envelope(EventKind::Known { items: vec![item] }) {
                self.deliver(event)?;
            }
        } else if try_rest
            && !self.device.running()
            && (self.device.is_open() || self.has_eligible_non_ui_rest_task())
        {
            self.try_begin_at_rest()?;
        }
        Ok(())
    }

    fn learn_items(&mut self, items: Vec<KnownItem>, try_rest: bool) -> Result<(), Vec<String>> {
        if items.is_empty() {
            return Ok(());
        }
        let mut changed = Vec::new();
        for item in items {
            if !known_holds(self.device.known(), &item) {
                self.device.learn(item.clone(), self.clock);
                changed.push(item);
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        if !self.device.is_open() {
            if self.device.running() && self.provided_capabilities.is_some() {
                if let Some(event) = self.event_envelope(EventKind::Known { items: changed }) {
                    self.deliver(event)?;
                }
            } else if try_rest && !self.device.running() && self.has_eligible_non_ui_rest_task() {
                self.try_begin_at_rest()?;
            }
            return Ok(());
        }
        if self.device.running() {
            if let Some(event) = self.event_envelope(EventKind::Known { items: changed }) {
                self.deliver(event)?;
            }
        } else if try_rest {
            self.try_begin_at_rest()?;
        }
        Ok(())
    }

    fn try_begin_at_rest(&mut self) -> Result<(), Vec<String>> {
        if self.device.running() {
            return Ok(());
        }
        if !self.device.is_open() && !self.has_eligible_non_ui_rest_task() {
            return Ok(());
        }
        let id = self.device.start_id(RecordId(7));
        let known = self.device.known().clone();
        let gate = self.capability_gate();
        match begin_at_rest_with_gate(
            self.plan,
            &self.device.disk.counts,
            self.device.marks(),
            &known,
            &self.held_answers,
            Side::Client,
            self.clock,
            id,
            None,
            gate.as_ref(),
        ) {
            Ok((begun, marks)) => {
                *self.device.marks_mut() = marks;
                self.finish_begun(begun)?;
            }
            Err(why) => {
                if let Some(after) = rested_with_gate(
                    self.plan,
                    &self.device.disk.counts,
                    self.device.marks(),
                    &known,
                    &self.held_answers,
                    Side::Client,
                    self.clock,
                    gate.as_ref(),
                ) {
                    *self.device.marks_mut() = after;
                }
                if matches!(why, Declined::Known | Declined::Fields) {
                    self.last_step_declined = Some(vec![describe_declined(
                        self.plan,
                        &Trigger::Rest,
                        Side::Client,
                        why,
                    )]);
                }
            }
        }
        Ok(())
    }

    fn finish_begun(&mut self, begun: nux_machine::Begun) -> Result<(), Vec<String>> {
        let before = self.device.before_start();
        self.device.disk.counts = begun.counts;
        let ended_immediately = begun.record.ended().is_some();
        self.device
            .start(begun.record, begun.joined, self.environment.clone());
        self.apply_step_effects(&begun.effects, false)?;
        if !ended_immediately {
            self.deliver(begun.event)?;
            if self.device.drop_unstarted(before).is_some() {
                self.engine = Engine::default().with_uses(self.plan.tables());
            }
        }
        Ok(())
    }

    fn trigger_event(&mut self, name: &str, fields: Vec<Value>) -> Result<(), Vec<String>> {
        let trigger = Trigger::Event {
            name: name.to_owned(),
            fields,
        };
        let t = self.plan.tables();
        for idx in 0..t.entries.len() {
            let Some(entry_u32) = u32::try_from(idx).ok() else {
                continue;
            };
            let entry = EntryId(entry_u32);
            let Some(row) = t.entries.get(idx) else {
                continue;
            };
            let matches_event =
                matches!(&row.on, primer_plan::On::Event(ev) if t.string(*ev) == Some(name));
            let required = if matches_event {
                self.hearing_required(name)
            } else {
                &[]
            };
            if matches_event && self.provided_capabilities.is_some() {
                let missing = self.missing_provided(required);
                if !missing.is_empty() && !(row.within.is_some() && missing.as_slice() == ["ui"]) {
                    let list = missing
                        .iter()
                        .map(|cap| format!("`{cap}`"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.provided_declined.push(format!(
                        "event `{name}` requires {list}, which is not provided by the active `provide` override"
                    ));
                    return Ok(());
                }
            }
            // When `provide` explicitly satisfies a non-UI client hearing
            // (for example, `provide device` for an action declaring `needs device`
            // without `ui`), `nux-machine::begin` still checks `here == true` for
            // any `Home::Client` action. Temporarily pass `here = true` to `begin`
            // and restore the real `here` value on the new record before executing
            // `EventKind::Start`.
            let allow_non_ui_client = matches_event
                && self.provided_capabilities.is_some()
                && !required.iter().any(|c| c == "ui")
                && self.device.known().here.value != Value::Bool(true);
            let begin_known = if allow_non_ui_client {
                let mut k = self.device.known().clone();
                k.here = FactKnown {
                    value: Value::Bool(true),
                    changed: Some(self.clock),
                    became_true: Some(self.clock),
                };
                Some(k)
            } else {
                None
            };
            let known_ref = begin_known.as_ref().unwrap_or_else(|| self.device.known());
            let id = self.device.start_id(RecordId(7));
            match begin(
                self.plan,
                &self.device.disk.counts,
                known_ref,
                &self.held_answers,
                entry,
                &trigger,
                Side::Client,
                self.clock,
                id,
                None,
            ) {
                Ok(mut begun) => {
                    if allow_non_ui_client {
                        let mut saved = begun.record.save();
                        saved.known.here = self.device.known().here.clone();
                        if let Ok(loaded) = Record::load(self.plan, saved) {
                            begun.record = loaded;
                        }
                    }
                    self.finish_begun(begun)?;
                    return Ok(());
                }
                Err(Declined::NotItsTrigger) => {}
                Err(why @ (Declined::Known | Declined::Fields)) => {
                    self.not_begun.push((trigger.clone(), Side::Client, why));
                    self.last_step_declined =
                        Some(vec![describe_declined(self.plan, &trigger, Side::Client, why)]);
                    return Ok(());
                }
                Err(why) => {
                    self.not_begun.push((trigger.clone(), Side::Client, why));
                }
            }
        }
        Ok(())
    }

    fn due_by(&self, to: Moment) -> Option<Moment> {
        if !self.device.is_open() && self.provided_capabilities.is_none() {
            return None;
        }
        self.record()?.wake().filter(|at| *at <= to)
    }

    fn set_clock(&mut self, to: Moment) -> Result<(), Vec<String>> {
        self.clock = to;
        if !self.device.is_open() && self.provided_capabilities.is_none() {
            return Ok(());
        }
        if let Some(wake) = self.record().and_then(Record::wake)
            && wake <= to
        {
            let prev = wake;
            if let Some(event) = self.event_envelope(EventKind::Wake) {
                self.deliver(event)?;
            }
            if self.record().and_then(Record::wake) == Some(prev) {
                return Err(vec![format!(
                    "the wake at {} asked to be woken at that same moment again",
                    when(prev)
                )]);
            }
        }
        Ok(())
    }

    fn move_clock(&mut self, times: &mut NextTimes, to: Moment) -> Result<(), Vec<String>> {
        let mut stops = 0usize;
        loop {
            let due = self.due_by(to);
            let stop = due.map_or(to, |at| at.max(self.clock));
            if let Some(changed) = times.last_change(self.clock, stop) {
                self.set_clock(changed)?;
                let items = times.answer_at(changed);
                self.learn_items(items, true)?;
                continue;
            }
            if stop >= to {
                self.set_clock(to)?;
                let items = times.answer_at(to);
                self.learn_items(items, true)?;
                return Ok(());
            }
            if stops >= CATCH_UP_LIMIT {
                return Err(vec![format!(
                    "moving the clock stopped after the most wakes one move delivers, with a wake still asked for at {}",
                    when(stop)
                )]);
            }
            stops = stops.saturating_add(1);
            self.set_clock(stop)?;
            let items = times.answer_at(stop);
            self.learn_items(items, true)?;
        }
    }

    pub(crate) fn clock_by(&mut self, times: &mut NextTimes, delta: i64) -> Result<(), Vec<String>> {
        let to = self.clock.after(delta);
        self.move_clock(times, to)?;
        self.tell_settings()
    }

    pub(crate) fn app_closes(&mut self) -> Result<(), Vec<String>> {
        if !self.device.is_open() {
            return Ok(());
        }
        let here_false = KnownItem::Fact {
            fact: KnownFact::Here,
            value: Value::Bool(false),
            changed: self.clock,
            became_true: None,
        };
        self.learn_items(vec![here_false], false)?;
        self.device.closes(self.clock);
        Ok(())
    }

    pub(crate) fn app_opens(&mut self, times: &mut NextTimes) -> Result<(), Vec<String>> {
        if self.device.is_open() {
            return Ok(());
        }
        let now = self.clock;
        if self.device.running() {
            let kept = self.device.begin_catch_up();
            let mut since = self.device.away_from(None, now);
            let mut wakes = 0usize;
            while wakes < CATCH_UP_LIMIT {
                let Some(due) = self.device.catch_up_next(now, since) else {
                    break;
                };
                let at = due.at();
                self.clock = at;
                let mut items = copy_news_at(kept.as_ref(), self.device.known(), self.record(), at);
                for item in times.items_at(at) {
                    nux_client_host::keep_latest(&mut items, item);
                }
                if !items.is_empty()
                    && let Some(event) = self.event_envelope(EventKind::Known { items })
                {
                    self.deliver(event)?;
                }
                match due {
                    CatchUp::Learned(_) => since = None,
                    CatchUp::Wake(_) => {
                        wakes = wakes.saturating_add(1);
                        if self.record().and_then(Record::wake).is_some_and(|w| w <= at) {
                            if let Some(event) = self.event_envelope(EventKind::Wake) {
                                self.deliver(event)?;
                            }
                        }
                    }
                }
                if !self.device.running() {
                    break;
                }
            }
            self.clock = now;
        }
        self.device.opens();
        let here_true = KnownItem::Fact {
            fact: KnownFact::Here,
            value: Value::Bool(true),
            changed: now,
            became_true: Some(now),
        };
        let mut opening = vec![here_true];
        for item in times.answer_at(now) {
            nux_client_host::keep_latest(&mut opening, item);
        }
        for item in &opening {
            self.device.learn(item.clone(), now);
        }
        if self.device.running() {
            let items = self.device.opening_known(opening);
            if !items.is_empty()
                && let Some(event) = self.event_envelope(EventKind::Known { items })
            {
                self.deliver(event)?;
            }
        } else {
            self.try_begin_at_rest()?;
        }
        self.tell_settings()
    }

    fn tell_settings(&mut self) -> Result<(), Vec<String>> {
        if let Some(told) = environment_of(&self.environment, &self.settings) {
            self.environment = told.clone();
            if self.device.running()
                && let Some(event) = self.event_envelope(EventKind::Environment { environment: told })
            {
                self.deliver(event)?;
            } else {
                self.device.alive.view.environment = self.environment.clone();
            }
            self.update_device_resource()?;
        }
        let Some((width, height)) = self.settings.size else {
            return Ok(());
        };
        if !self.device.running() {
            return Ok(());
        }
        let placed = Placed {
            width: Number::new(f64::from(width)).unwrap_or(Number::ZERO),
            height: Number::new(f64::from(height)).unwrap_or(Number::ZERO),
            ..Placed::default()
        };
        let instances: Vec<Instance> = self
            .record()
            .map(|r| r.stack().iter().map(|on| on.instance).collect())
            .unwrap_or_default();
        for instance in instances {
            if self.view().of(instance).is_some_and(|view| view.place != placed)
                && let Some(event) = self.event_envelope(EventKind::Place { instance, place: placed })
            {
                self.deliver(event)?;
            }
        }
        Ok(())
    }

    fn in_front(&self) -> Result<(), Vec<String>> {
        if !self.started() {
            return Err(self.no_experience_lines());
        }
        if let Some(ending) = self.ended() {
            return Err(vec![describe_ending(&ending)]);
        }
        if !self.device.is_open() {
            return Err(vec!["the app is closed".to_owned()]);
        }
        Ok(())
    }

    fn arm_showing(&self, instance: Instance, path: &[Step], region: RegionId) -> Option<u32> {
        let tables = self.plan.tables();
        let engine_path = physical_path(tables, path);
        if let Some(arm) = self.engine.arm_showing(instance, &engine_path, region) {
            return Some(arm);
        }
        let row = tables.regions.get(region.index())?;
        let comp = tables.components.get(row.component.index())?;
        let offset = usize::try_from(region.0.checked_sub(comp.regions.start)?).ok()?;
        let (_, state) = node_at(self.view(), instance, path)?;
        let arm = state.showing.get(offset).copied().flatten()?;
        if row.kind == primer_plan::RegionKind::Children {
            let mut child_path = path.to_vec();
            child_path.push(Step { region, key: Key::Arm(arm) });
            return node_at(self.view(), instance, &child_path).is_some().then_some(arm);
        }
        let arm_row = tables.arms.get(row.arms.nth(arm)?.index())?;
        if arm_row.is_placed() {
            let mut child_path = path.to_vec();
            child_path.push(Step { region, key: Key::Arm(arm) });
            let (_, child_state) = node_at(self.view(), instance, &child_path)?;
            if let primer_plan::Shows::Component { component, .. } = arm_row.shows
                && let Some(&first_el) = self.plan.instance_content(component).first()
                && let Some(before) = self.plan.instance_place(first_el)
            {
                let base = child_state.made_with?;
                return self
                    .engine
                    .has_made(instance, &engine_path, base.checked_add(before)?)
                    .then_some(arm);
            }
            return Some(arm);
        }
        if row.kind == primer_plan::RegionKind::Use {
            let mut child_path = path.to_vec();
            child_path.push(Step { region, key: Key::Arm(arm) });
            return node_at(self.view(), instance, &child_path).is_some().then_some(arm);
        }
        let first = state.made.get(offset).copied().flatten()?;
        (arm_row.route == ArmRoute::Created && self.engine.has_made(instance, &engine_path, first))
            .then_some(arm)
    }

    fn hidden<'s>(
        &self,
        instance: Instance,
        path: &[Step],
        sides: &'s [IfSide],
    ) -> Option<(&'s IfSide, Option<u32>)> {
        sides.iter().find_map(|side| {
            let showing = self.arm_showing(instance, path, side.region);
            (showing != Some(side.arm)).then_some((side, showing))
        })
    }

    fn there<'e>(&self, element: &'e Element) -> Result<(&'e ElementOn, Instance), Vec<String>> {
        self.in_front()?;
        let tables = self.plan.tables();
        let screens = || element.on.iter().map(|on| on.screen.clone()).collect::<Vec<_>>();
        let top = self.on_top().and_then(|(instance, comp)| Some((instance, comp?)));
        let Some((instance, component)) = top else {
            return Err(vec![format!(
                "`{}` is not there: nothing is showing, and `{}` is on {}",
                element.id,
                element.id,
                listed(&screens())
            )]);
        };
        let matching: Vec<&ElementOn> = element.on.iter().filter(|on| on.component == component).collect();
        if matching.is_empty() {
            let top_name = self.component_name(component);
            return Err(vec![format!(
                "`{}` is not there: the component on top is `{top_name}`, and `{}` is on {}",
                element.id,
                element.id,
                listed(&screens())
            )]);
        }
        let mut first_err: Option<Vec<String>> = None;
        for on in matching {
            if let Some((side, showing)) = self.hidden(instance, &[], &on.under) {
                first_err.get_or_insert_with(|| vec![describe_under(&element.id, side, showing)]);
                continue;
            }
            let path = path_of(on);
            let mut failed = false;
            // Walk step-by-step so an enclosing guard at depth `d` is checked
            // only once `path[..d]` exists, and a missing `Key::Row` reports
            // the live keys currently rendered in that `for` region instead of
            // a misleading inner-guard failure.
            for d in 0..path.len() {
                if d > 0 {
                    let prefix = &path[..d];
                    for (guard_depth, side) in &on.nested_under {
                        if *guard_depth == d
                            && let Some((side, showing)) =
                                self.hidden(instance, prefix, core::slice::from_ref(side))
                        {
                            first_err.get_or_insert_with(|| {
                                vec![describe_under(&element.id, side, showing)]
                            });
                            failed = true;
                            break;
                        }
                    }
                    if failed {
                        break;
                    }
                }
                if node_at(self.view(), instance, &path[..=d]).is_none() {
                    if let Key::Row(want) = &path[d].key {
                        let diag = describe_missing_row_key(
                            self.view(),
                            instance,
                            &element.id,
                            &path[..d],
                            path[d].region,
                            want,
                        );
                        first_err.get_or_insert_with(|| vec![diag]);
                    } else {
                        let top_name = self.component_name(component);
                        first_err.get_or_insert_with(|| {
                            vec![format!(
                                "`{}` is not there: the component on top is `{top_name}`, and `{}` is on {}",
                                element.id,
                                element.id,
                                listed(&screens())
                            )]
                        });
                    }
                    failed = true;
                    break;
                }
            }
            if failed {
                continue;
            }
            for (guard_depth, side) in &on.nested_under {
                if *guard_depth >= path.len()
                    && let Some((side, showing)) =
                        self.hidden(instance, &path, core::slice::from_ref(side))
                {
                    first_err.get_or_insert_with(|| vec![describe_under(&element.id, side, showing)]);
                    failed = true;
                    break;
                }
            }
            if failed {
                continue;
            }
            return Ok((on, instance));
        }
        let top_name = tables
            .components
            .get(component.index())
            .map_or_else(|| "?".to_owned(), |row| named(self.plan, row.name));
        Err(first_err.unwrap_or_else(|| {
            vec![format!(
                "`{}` is not there: the component on top is `{top_name}`, and `{}` is on {}",
                element.id,
                element.id,
                listed(&screens())
            )]
        }))
    }

    fn text_property_at(
        &self,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        object: ObjectId,
        key: &str,
    ) -> Option<String> {
        let tables = self.plan.tables();
        let engine_path = physical_path(tables, path);
        let binding = tables.bindings_of(component).and_then(|bindings| {
            let start = tables.components.get(component.index())?.bindings.start;
            let offset = bindings
                .iter()
                .position(|row| row.object == object && tables.string(row.key) == Some(key))?;
            Some(BindingId(start.checked_add(u32::try_from(offset).ok()?)?))
        });
        let targets = binding.map(|id| tables.binding_targets_of(id)).unwrap_or(&[]);
        if !targets.is_empty() {
            let (_, state) = node_at(self.view(), instance, path)?;
            for target in targets {
                let first = if let Some(before) = self.plan.instance_place(target.element) {
                    state.made_with?.checked_add(before)?
                } else {
                    let (arm, before) = self.plan.element_place(target.element)?;
                    let region = tables.arms.get(arm.index())?.region;
                    let row = tables.regions.get(region.index())?;
                    let comp = tables.components.get(row.component.index())?;
                    let offset = usize::try_from(region.0.checked_sub(comp.regions.start)?).ok()?;
                    let position = arm.0.checked_sub(row.arms.start)?;
                    if state.showing.get(offset).copied().flatten() != Some(position) {
                        continue;
                    }
                    state.made.get(offset).copied().flatten()?.checked_add(before)?
                };
                let id = first.checked_add(u64::from(target.position))?;
                if let Some(CommandValue::Text(text)) =
                    self.engine.made_property(instance, &engine_path, id, target.property)
                {
                    return Some(text.clone());
                }
            }
            return None;
        }
        if path.last().is_some_and(|step| is_placed_step(tables, step)) {
            return None;
        }
        if let Some(Value::Text(text)) = self.engine.property_at(tables, instance, &engine_path, object, key) {
            return Some(text.clone());
        }
        None
    }

    fn text_of(&self, instance: Instance, on: &ElementOn) -> (String, Vec<(String, u32)>) {
        let path = path_of(on);
        let mut words: Vec<String> = Vec::new();
        let mut joined: Vec<(String, u32)> = Vec::new();
        let mut paragraph_before = None;
        for line in &on.lines {
            if self.hidden(instance, &path, &line.under).is_some() {
                continue;
            }
            let line_path = if line.within.is_empty() {
                path.clone()
            } else {
                let mut combined = Vec::with_capacity(path.len() + line.within.len());
                combined.extend(path.iter().cloned());
                for within in &line.within {
                    combined.push(Step {
                        region: within.region,
                        key: match &within.key {
                            WithinKey::Arm(arm) => Key::Arm(*arm),
                            WithinKey::Row(key) => Key::Row(key.to_value()),
                        },
                    });
                }
                combined
            };
            let mut nested_hidden = false;
            for (depth, side) in &line.nested_under {
                let prefix_len = path.len().saturating_add(*depth).min(line_path.len());
                if self.hidden(instance, &line_path[..prefix_len], core::slice::from_ref(side)).is_some() {
                    nested_hidden = true;
                    break;
                }
            }
            if nested_hidden {
                continue;
            }
            let said = match &line.words {
                primer_compile::Words::Written(written) => Some(written.clone()),
                Words::Read { object, key } => {
                    self.text_property_at(instance, &line_path, line.view.unwrap_or(on.view), *object, key)
                }
            };
            let Some(said) = said.filter(|said| !said.is_empty()) else {
                continue;
            };
            match (line.paragraph, words.last_mut()) {
                (Some(paragraph), Some(last)) if paragraph_before == Some(paragraph) => {
                    last.push_str(&said);
                }
                _ => {
                    words.push(said);
                    joined.push((line.file.clone(), line.paragraph.unwrap_or(line.line)));
                }
            }
            paragraph_before = line.paragraph;
        }
        (words.join(" "), joined)
    }

    fn written_binding_in(
        &self,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        object: ObjectId,
        key: &str,
    ) -> Option<Value> {
        let t = self.plan.tables();
        let bindings = t.bindings_of(component)?;
        let offset = bindings
            .iter()
            .position(|row| row.object == object && t.string(row.key) == Some(key))?;
        let (_, state) = node_at(self.view(), instance, path)?;
        state.written.get(offset).and_then(Option::as_ref).cloned()
    }

    #[allow(clippy::too_many_arguments)]
    fn tapped(
        &mut self,
        instance: Instance,
        component: ComponentId,
        path: Vec<Step>,
        object: ObjectId,
        name: &str,
        heard: &str,
        values: Vec<Value>,
    ) -> Result<(), Vec<String>> {
        let t = self.plan.tables();
        let is_toggle = heard == TAP
            && t.islands.iter().any(|i| {
                i.component == component
                    && i.object == object
                    && i.control_kind == primer_plan::IslandRow::CONTROL_TOGGLE
            });
        if is_toggle {
            if matches!(
                self.written_binding_in(
                    instance,
                    &path,
                    component,
                    object,
                    primer_plan::property::words::CONTROL_DISABLED,
                ),
                Some(Value::Bool(true))
            ) {
                return Ok(());
            }
            let checked = matches!(
                self.written_binding_in(
                    instance,
                    &path,
                    component,
                    object,
                    primer_plan::property::words::CONTROL_CHECKED,
                ),
                Some(Value::Bool(true))
            );
            let Some(handler) = t
                .handlers
                .iter()
                .position(|h| {
                    h.component == component && h.object == object && t.string(h.event) == Some(CHANGE)
                })
                .and_then(|at| u32::try_from(at).ok())
            else {
                return Ok(());
            };
            if let Some(event) = self.event_envelope(EventKind::Scene {
                instance,
                path,
                heard: Heard::Handler(HandlerId(handler)),
                values: vec![Value::Bool(!checked)],
            }) {
                self.deliver(event)?;
            }
            return Ok(());
        }
        let Some(handler) = t
            .handlers
            .iter()
            .position(|h| h.component == component && h.object == object && t.string(h.event) == Some(heard))
            .and_then(|at| u32::try_from(at).ok())
        else {
            if let Some(route) = self.top_route() {
                return Err(vec![format!(
                    "the route on top is `{route}`, with no element `{name}` that takes a tap"
                )]);
            }
            return Err(vec![format!("nothing on top takes `{name}`")]);
        };
        if let Some(event) = self.event_envelope(EventKind::Scene {
            instance,
            path,
            heard: Heard::Handler(HandlerId(handler)),
            values,
        }) {
            self.deliver(event)?;
        }
        Ok(())
    }

    fn type_in(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        typed: &Typed,
    ) -> Result<(), Vec<String>> {
        let name = self.names.name(component, object).unwrap_or("?").to_owned();
        let most = self
            .plan
            .tables()
            .islands
            .iter()
            .find(|island| island.component == component && island.object == object)
            .map(|island| island.maxlength);
        let text = match (typed, most) {
            (Typed::Text(text), Some(most)) => Some(primer_plan::field::kept(text, most)),
            (Typed::Text(_), None) => return Err(vec![format!("nothing on top takes `{name}`")]),
            (Typed::Enter, _) => None,
        };
        if let Some(text) = &text
            && let Some(Value::Text(ref shown)) =
                property_in_view(self.plan, self.view(), &self.engine, instance, &path, component, object, VALUE)
            && shown == text
        {
            return Ok(());
        }
        let (event, values) = match text {
            Some(text) => (CHANGE, vec![Value::Text(text)]),
            None => (SUBMIT, Vec::new()),
        };
        self.tapped(instance, component, path, object, &name, event, values)
    }

    fn slide_in(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        value: f64,
    ) -> Result<(), Vec<String>> {
        let name = self.names.name(component, object).unwrap_or("?").to_owned();
        let is_slider = self.plan.tables().islands.iter().any(|i| {
            i.component == component
                && i.object == object
                && i.control_kind == primer_plan::IslandRow::CONTROL_SLIDER
        });
        if !is_slider {
            return Err(vec![format!("nothing on top takes `{name}`")]);
        }
        if matches!(
            self.written_binding_in(
                instance,
                &path,
                component,
                object,
                primer_plan::property::words::CONTROL_DISABLED,
            ),
            Some(Value::Bool(true))
        ) {
            return Ok(());
        }
        let min = match self.written_binding_in(
            instance,
            &path,
            component,
            object,
            primer_plan::property::words::CONTROL_MIN,
        ) {
            Some(Value::Number(v)) => v.get(),
            _ => 0.0,
        };
        let max = match self.written_binding_in(
            instance,
            &path,
            component,
            object,
            primer_plan::property::words::CONTROL_MAX,
        ) {
            Some(Value::Number(v)) => v.get(),
            _ => 100.0,
        };
        let step_val = match self.written_binding_in(
            instance,
            &path,
            component,
            object,
            primer_plan::property::words::CONTROL_STEP,
        ) {
            Some(Value::Number(v)) if v.get() > 0.0 => Some(v.get()),
            _ => None,
        };
        let snapped = primer_plan::field::snap_slider(value, min, max, step_val);
        let t = self.plan.tables();
        let has_change = t
            .handlers
            .iter()
            .any(|h| h.component == component && h.object == object && t.string(h.event) == Some(CHANGE));
        if !has_change {
            return Ok(());
        }
        self.tapped(
            instance,
            component,
            path,
            object,
            &name,
            CHANGE,
            vec![Value::Number(Number::saturate(snapped))],
        )
    }

    fn scroll_snap_to(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        target_idx: u32,
    ) -> Result<(), Vec<String>> {
        let name = self.names.name(component, object).unwrap_or("?").to_owned();
        if let Some((_, slot)) = self
            .scroll_snap_indices
            .iter_mut()
            .find(|((inst, p, obj), _)| *inst == instance && *p == path && *obj == object)
        {
            *slot = target_idx;
        } else {
            self.scroll_snap_indices
                .push(((instance, path.clone(), object), target_idx));
        }
        let t = self.plan.tables();
        let has_change = t
            .handlers
            .iter()
            .any(|h| h.component == component && h.object == object && t.string(h.event) == Some(CHANGE));
        if !has_change {
            return Ok(());
        }
        self.tapped(
            instance,
            component,
            path,
            object,
            &name,
            CHANGE,
            vec![Value::Number(Number::saturate(f64::from(target_idx)))],
        )
    }

    fn scroll_snap_swipe(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        direction: SwipeDirection,
    ) -> Result<(), Vec<String>> {
        let current = match self.written_binding_in(
            instance,
            &path,
            component,
            object,
            primer_plan::property::words::SCROLL_INDEX,
        ) {
            Some(Value::Number(v)) if v.get().is_finite() => v.get().max(0.0).round() as u32,
            _ => self
                .scroll_snap_indices
                .iter()
                .find_map(|((inst, p, obj), idx)| {
                    (*inst == instance && *p == path && *obj == object).then_some(*idx)
                })
                .unwrap_or(0),
        };
        let next = match direction {
            SwipeDirection::Left | SwipeDirection::Up => current.saturating_add(1),
            SwipeDirection::Right | SwipeDirection::Down => current.saturating_sub(1),
        };
        if next == current {
            return Ok(());
        }
        self.scroll_snap_to(instance, path, component, object, next)
    }

    fn select_in(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        value: &str,
    ) -> Result<(), Vec<String>> {
        let name = self.names.name(component, object).unwrap_or("?").to_owned();
        let is_select = self.plan.tables().islands.iter().any(|i| {
            i.component == component
                && i.object == object
                && i.control_kind == primer_plan::IslandRow::CONTROL_SELECT
        });
        if !is_select {
            return Err(vec![format!("nothing on top takes `{name}`")]);
        }
        if matches!(
            self.written_binding_in(
                instance,
                &path,
                component,
                object,
                primer_plan::property::words::CONTROL_DISABLED,
            ),
            Some(Value::Bool(true))
        ) {
            return Ok(());
        }
        if !select_has_enabled_option_in(self.plan, self.view(), instance, &path, component, object, value) {
            return Err(vec![format!("nothing on top takes `{name}:{value}`")]);
        }
        let t = self.plan.tables();
        let has_change = t
            .handlers
            .iter()
            .any(|h| h.component == component && h.object == object && t.string(h.event) == Some(CHANGE));
        if !has_change {
            return Ok(());
        }
        self.tapped(
            instance,
            component,
            path,
            object,
            &name,
            CHANGE,
            vec![Value::Text(value.to_owned())],
        )
    }

    fn swiped(&mut self, does: SwipeDoes) -> Result<(), Vec<String>> {
        match does {
            SwipeDoes::Stays => Ok(()),
            SwipeDoes::Presses { instance, handler } => {
                if let Some(event) = self.event_envelope(EventKind::Scene {
                    instance,
                    path: Vec::new(),
                    heard: Heard::Handler(handler),
                    values: Vec::new(),
                }) {
                    self.deliver(event)?;
                }
                Ok(())
            }
            SwipeDoes::Closes { instance } => {
                if let Some(event) = self.event_envelope(EventKind::Closed { instance }) {
                    self.deliver(event)?;
                }
                Ok(())
            }
        }
    }

    fn swipe_action(&self) -> Result<SwipeDoes, Vec<String>> {
        self.in_front()?;
        let stack: Vec<OnStack> = self.record().map(|r| r.stack().to_vec()).unwrap_or_default();
        let t = self.plan.tables();
        let Some(top) = stack.last().copied() else {
            return Err(vec![SwipeStill::NoSheet(None).to_string()]);
        };
        let mut sheet = None;
        let mut at = page::bottom(t, &stack, stack.len().saturating_sub(1));
        while let Some(index) = at {
            match stack
                .get(index)
                .and_then(|on| self.route_shown(on.shown))
                .map(|(_, presentation, _)| presentation)
            {
                Some(Presentation::Sheet) => {
                    sheet = Some(index);
                    break;
                }
                Some(Presentation::Push) if index > 0 => {
                    at = page::bottom(t, &stack, index.saturating_sub(1));
                }
                _ => break,
            }
        }
        let Some(sheet) = sheet else {
            let (route, presentation, _) = self
                .route_shown(top.shown)
                .unwrap_or_else(|| ("?".to_owned(), Presentation::Push, Swipe::Unsaid));
            return Err(vec![SwipeStill::NoSheet(Some((route, presentation))).to_string()]);
        };
        match swipe_would(t, &stack, self.view(), sheet, nux_machine::Gesture::Down) {
            None | Some(SwipeDoes::Stays) => {
                let on = stack.get(sheet).copied().unwrap_or(top);
                let (route, _, swipe) = self
                    .route_shown(on.shown)
                    .unwrap_or_else(|| ("?".to_owned(), Presentation::Sheet, Swipe::Unsaid));
                let still = match swipe {
                    Swipe::Control { id, .. } => SwipeStill::Disabled {
                        sheet: route,
                        control: t.string(id).unwrap_or("?").to_owned(),
                        page: self
                            .component_shown(top.shown)
                            .map_or_else(|| "?".to_owned(), |c| self.component_name(c)),
                    },
                    Swipe::None | Swipe::Unsaid => SwipeStill::CannotSwipe(route),
                };
                Err(vec![still.to_string()])
            }
            Some(does) => Ok(does),
        }
    }

    pub(crate) fn can_swipe(&self) -> bool {
        self.swipe_action().is_ok()
    }

    pub(crate) fn swipe(&mut self) -> Result<(), Vec<String>> {
        let does = self.swipe_action()?;
        self.swiped(does)?;
        self.tell_settings()
    }

    fn swipe_back_action(&self) -> Result<SwipeDoes, Vec<String>> {
        self.in_front()?;
        let stack: Vec<OnStack> = self.record().map(|r| r.stack().to_vec()).unwrap_or_default();
        let t = self.plan.tables();
        let Some(top) = stack.last().copied() else {
            return Err(vec![SwipeStill::NoPushedPage(None).to_string()]);
        };
        let index = page::bottom(t, &stack, stack.len().saturating_sub(1)).unwrap_or(0);
        let pushed = stack.get(index).copied().unwrap_or(top);
        let (route, presentation, swipe) = self
            .route_shown(pushed.shown)
            .unwrap_or_else(|| ("?".to_owned(), Presentation::Push, Swipe::Unsaid));
        if presentation != Presentation::Push {
            return Err(vec![
                SwipeStill::NoPushedPage(Some((route, presentation))).to_string(),
            ]);
        }
        if index == 0 {
            return Err(vec![SwipeStill::FirstPage(route).to_string()]);
        }
        match swipe_would(t, &stack, self.view(), index, nux_machine::Gesture::Back) {
            None | Some(SwipeDoes::Stays) => {
                let still = match (pushed.shown, swipe) {
                    (MachineShown::Route(_), _) => SwipeStill::NoPushedPage(Some((route, presentation))),
                    (MachineShown::Entry(_), Swipe::Control { id, .. }) => SwipeStill::BackDisabled {
                        route,
                        control: t.string(id).unwrap_or("?").to_owned(),
                        page: self
                            .component_shown(top.shown)
                            .map_or_else(|| "?".to_owned(), |c| self.component_name(c)),
                    },
                    (MachineShown::Entry(_), Swipe::None | Swipe::Unsaid) => {
                        SwipeStill::CannotSwipeBack(route)
                    }
                };
                Err(vec![still.to_string()])
            }
            Some(does) => Ok(does),
        }
    }

    pub(crate) fn can_swipe_back(&self) -> bool {
        self.swipe_back_action().is_ok()
    }

    pub(crate) fn swipe_back(&mut self) -> Result<(), Vec<String>> {
        let does = self.swipe_back_action()?;
        self.swiped(does)?;
        self.tell_settings()
    }

    pub(crate) fn can_back(&self) -> bool {
        if self.in_front().is_err() {
            return false;
        }
        let stack: Vec<OnStack> = self.record().map(|r| r.stack().to_vec()).unwrap_or_default();
        let t = self.plan.tables();
        let Some(top) = stack.last().copied() else {
            return false;
        };
        let index = page::bottom(t, &stack, stack.len().saturating_sub(1)).unwrap_or(0);
        let bottom = stack.get(index).copied().unwrap_or(top);
        let Some((_, presentation, _)) = self.route_shown(bottom.shown) else {
            return false;
        };
        match presentation {
            Presentation::Push if index > 0 => self.can_swipe_back(),
            Presentation::Sheet => self.can_swipe(),
            _ => false,
        }
    }

    pub(crate) fn back(&mut self) -> Result<(), Vec<String>> {
        self.in_front()?;
        let stack: Vec<OnStack> = self.record().map(|r| r.stack().to_vec()).unwrap_or_default();
        let t = self.plan.tables();
        let Some(top) = stack.last().copied() else {
            return Err(vec![SwipeStill::NoBack(None).to_string()]);
        };
        let index = page::bottom(t, &stack, stack.len().saturating_sub(1)).unwrap_or(0);
        let bottom = stack.get(index).copied().unwrap_or(top);
        let (route, presentation, _) = self
            .route_shown(bottom.shown)
            .unwrap_or_else(|| ("?".to_owned(), Presentation::Push, Swipe::Unsaid));
        match presentation {
            Presentation::Push if index > 0 => self.swipe_back(),
            Presentation::Sheet => self.swipe(),
            Presentation::Push => Err(vec![SwipeStill::FirstPage(route).to_string()]),
            _ => Err(vec![
                SwipeStill::NoBack(Some((route, presentation))).to_string(),
            ]),
        }
    }

    fn navigate(&mut self, address: &str, refused: bool) -> Result<(), Vec<String>> {
        let t = self.plan.tables();
        let open = self.device.running();
        if !open || !nux_machine::takes(t, address) {
            if refused {
                return Ok(());
            }
            let hears = t.router.is_some_and(|router| router.navigate.is_some());
            let err = if !hears {
                NavigateFailed::NoOnNavigate
            } else if !open {
                NavigateFailed::NotOpen(address.to_owned())
            } else if !nux_machine::readable(address) {
                NavigateFailed::Unreadable(address.to_owned())
            } else {
                NavigateFailed::NoMatch(address.to_owned())
            };
            return Err(vec![err.to_string()]);
        }
        if let Some(event) = self.event_envelope(EventKind::Navigate {
            address: address.to_owned(),
        }) {
            self.deliver(event)?;
        }
        if refused {
            let route = self.top_route().unwrap_or_else(|| "none".to_owned());
            return Err(vec![
                NavigateFailed::Taken {
                    address: address.to_owned(),
                    route,
                }
                .to_string(),
            ]);
        }
        Ok(())
    }

    pub(crate) fn has_element(&self, element: &Element) -> bool {
        self.there(element).is_ok()
    }

    pub(crate) fn is_element_disabled(&self, element: &Element) -> bool {
        let Ok((on, instance)) = self.there(element) else {
            return true;
        };
        let path = path_of(on);
        self.control_is_disabled(instance, &path, on.view, on.object)
    }

    pub(crate) fn element_maxlength(&self, element: &Element) -> Option<u32> {
        let (on, _) = self.there(element).ok()?;
        self.plan
            .tables()
            .islands
            .iter()
            .find(|island| island.component == on.view && island.object == on.object)
            .map(|island| island.maxlength)
    }

    pub(crate) fn tap_element(&mut self, element: &Element) -> Result<(), Vec<String>> {
        let (on, instance) = self.there(element)?;
        let path = path_of(on);
        let comp = on.view;
        let obj = on.object;
        self.tapped(instance, comp, path, obj, &element.id, TAP, Vec::new())?;
        self.tell_settings()
    }

    pub(crate) fn tap_live_control(
        &mut self,
        instance: Instance,
        path: Vec<Step>,
        component: ComponentId,
        object: ObjectId,
        id: &str,
    ) -> Result<(), Vec<String>> {
        self.in_front()?;
        self.tapped(instance, component, path, object, id, TAP, Vec::new())?;
        self.tell_settings()
    }

    pub(crate) fn type_element(
        &mut self,
        element: &Element,
        typed: &Typed,
    ) -> Result<(), Vec<String>> {
        let (on, instance) = self.there(element)?;
        let path = path_of(on);
        self.type_in(instance, path, on.view, on.object, typed)?;
        self.tell_settings()
    }

    pub(crate) fn select_element(
        &mut self,
        element: &Element,
        value: &str,
    ) -> Result<(), Vec<String>> {
        let (on, instance) = self.there(element)?;
        let path = path_of(on);
        self.select_in(instance, path, on.view, on.object, value)?;
        self.tell_settings()
    }

    pub(crate) fn press_key(&mut self, key: &str) -> Result<(), Vec<String>> {
        if key == "Escape" {
            if let Some(ov) = self
                .mounted_overlays
                .iter()
                .rev()
                .find(|m| m.anchor_live)
                .cloned()
            {
                self.last_focus_explicitly_set = false;
                let delivered = if let Some(h) = ov.dismiss
                    && let Some(event) = self.event_envelope(EventKind::Scene {
                        instance: ov.instance,
                        path: ov.path.clone(),
                        heard: Heard::Handler(h),
                        values: Vec::new(),
                    }) {
                    self.deliver(event).map(|_| ())
                } else {
                    Ok(())
                };
                let still_mounted = self.mounted_overlays.iter().any(|m| {
                    m.instance == ov.instance
                        && m.path == ov.path
                        && m.component == ov.component
                        && m.object == ov.object
                });
                if delivered.is_ok()
                    && still_mounted
                    && !self.last_focus_explicitly_set
                    && let Some((top_instance, live_comps)) = self.live_top_components()
                {
                    let other_active_trap = self
                        .mounted_overlays
                        .iter()
                        .rev()
                        .find(|m| {
                            m.instance == top_instance
                                && m.anchor_live
                                && m.trap_focus
                                && !(m.instance == ov.instance
                                    && m.path == ov.path
                                    && m.component == ov.component
                                    && m.object == ov.object)
                        })
                        .cloned();
                    if let Some(restore) = self.overlay_restore_target_within(
                        &ov,
                        top_instance,
                        &live_comps,
                        other_active_trap.as_ref(),
                    ) {
                        self.focused = Some(restore);
                    } else if let Some(trap) = other_active_trap.as_ref()
                        && self
                            .focused
                            .as_ref()
                            .is_none_or(|f| !self.control_within_overlay(f, trap))
                    {
                        self.focused =
                            self.first_focusable_in_overlay(top_instance, &live_comps, trap);
                    }
                }
                delivered?;
                self.tell_settings()
            } else if let Some((fi, fp, fc, fo)) = self.focused.clone() {
                self.fire_object_handler(fi, fp, fc, fo, "keydown", vec![Value::text(key)])?;
                self.tell_settings()
            } else {
                Ok(())
            }
        } else if let Some((fi, fp, fc, fo)) = self.focused.clone() {
            self.fire_object_handler(fi, fp, fc, fo, "keydown", vec![Value::text(key)])?;
            self.tell_settings()
        } else {
            Ok(())
        }
    }

    fn control_label(
        &self,
        instance: Instance,
        path: &[Step],
        component: ComponentId,
        object: ObjectId,
    ) -> Option<String> {
        if let Some(Value::Text(ref text)) = self.written_binding_in(
            instance,
            path,
            component,
            object,
            primer_plan::property::words::CONTROL_LABEL,
        ) && !text.trim().is_empty()
        {
            return Some(text.clone());
        }
        const TYPE_SEMANTIC_DATA: u16 = 668;
        const PROP_SEMANTIC_LABEL: u16 = 983;
        let t = self.plan.tables();
        if let Some((el_id, _)) = self.plan.made_object(component, object)
            && let Some(objs) = t.element_objects_of(el_id)
            && let Some(el) = t.elements.get(el_id.index())
        {
            for (pos, obj) in objs.iter().enumerate() {
                if obj.kind != TYPE_SEMANTIC_DATA {
                    continue;
                }
                if let Ok(off) = u32::try_from(pos)
                    && let Some(consts) = t.constants_of(el.objects.start.saturating_add(off))
                {
                    for c in consts {
                        if c.property == PROP_SEMANTIC_LABEL
                            && let primer_plan::EngineValue::Text(str_id) = c.value
                            && let Some(text) = t.string(str_id)
                            && !text.trim().is_empty()
                        {
                            return Some(text.to_owned());
                        }
                    }
                }
            }
        }
        None
    }

    pub(crate) fn live_dismiss_candidates(&self) -> Vec<LiveControlCandidate> {
        if self.in_front().is_err() {
            return Vec::new();
        }
        let Some((top_instance, components)) = self.live_top_components() else {
            return Vec::new();
        };
        let Some(scene) = self.engine.scene(top_instance) else {
            return Vec::new();
        };
        let tables = self.plan.tables();

        let mut swipe_controls = std::collections::BTreeSet::new();
        if let Some(record) = self.record() {
            let stack = record.stack();
            if let Some(top) = stack.last()
                && let Some((_, _, Swipe::Control { id, .. })) = self.route_shown(top.shown)
                && let Some(name) = tables.string(id)
            {
                swipe_controls.insert(name.to_owned());
            }
            let mut at = page::bottom(tables, &stack, stack.len().saturating_sub(1));
            while let Some(idx) = at {
                if let Some(on) = stack.get(idx)
                    && let Some((_, presentation, swipe)) = self.route_shown(on.shown)
                {
                    if let Swipe::Control { id, .. } = swipe
                        && let Some(name) = tables.string(id)
                    {
                        swipe_controls.insert(name.to_owned());
                    }
                    if presentation == Presentation::Push && idx > 0 {
                        at = page::bottom(tables, &stack, idx.saturating_sub(1));
                        continue;
                    }
                }
                break;
            }
        }

        let vis = TopScreenVisibility::build(self, top_instance, scene, &components);

        let active_overlays: Vec<&MountedOverlay> = self
            .mounted_overlays
            .iter()
            .filter(|m| m.instance == top_instance && m.anchor_live)
            .collect();

        let mut out = Vec::new();
        let mut seen_selectors = std::collections::BTreeSet::new();
        for (path, comp) in &components {
            let engine_path = physical_path(tables, path);
            if !vis.artboard_is_visible(&engine_path) {
                continue;
            }
            for handler in &tables.handlers {
                if handler.component != *comp || tables.string(handler.event) != Some(TAP) {
                    continue;
                }
                let Some(id) = self.names.name(*comp, handler.object) else {
                    continue;
                };
                if !self.object_live_in(top_instance, path, *comp, handler.object)
                    || self.control_is_disabled(top_instance, path, *comp, handler.object)
                    || !vis.object_visually_visible(self, top_instance, path, *comp, handler.object)
                {
                    continue;
                }
                let is_swipe_control = swipe_controls.contains(id);
                let is_overlay_child = active_overlays.iter().any(|ov| {
                    if ov.path == *path && ov.component == *comp {
                        self.object_is_descendant_of(*comp, handler.object, ov.object)
                    } else if path.len() > ov.path.len()
                        && path.get(..ov.path.len()) == Some(ov.path.as_slice())
                        && let Some(step) = path.get(ov.path.len())
                        && let Some(region) = tables.regions.get(step.region.index())
                    {
                        region.component == ov.component
                            && self.object_is_descendant_of(ov.component, region.object, ov.object)
                    } else {
                        false
                    }
                });
                let label = self.control_label(top_instance, path, *comp, handler.object);

                let Some((selector, scoped_selector)) = self.format_live_selector(path, id) else {
                    continue;
                };
                let dedup_key = scoped_selector.as_deref().unwrap_or(selector.as_str()).to_owned();
                if !seen_selectors.insert(dedup_key) {
                    continue;
                }
                out.push(LiveControlCandidate {
                    id: id.to_owned(),
                    selector,
                    scoped_selector,
                    instance: top_instance,
                    path: path.clone(),
                    component: *comp,
                    object: handler.object,
                    is_swipe_control,
                    is_overlay_child,
                    label,
                });
            }
        }
        out
    }

    fn format_live_selector(&self, path: &[Step], id: &str) -> Option<(String, Option<String>)> {
        let tables = self.plan.tables();
        let base_id = primer_compile::words::quoted(id)?;
        let mut scopes: Vec<String> = Vec::new();
        let mut keys: Vec<String> = Vec::new();
        for step in path {
            if let Some(region) = tables.regions.get(step.region.index())
                && region.kind != primer_plan::RegionKind::For
                && let Some(arm_id) = match step.key {
                    Key::Arm(arm) => region.arms.nth(arm),
                    Key::Row(_) => region.arms.nth(0),
                }
                && let Some(arm_row) = tables.arms.get(arm_id.index())
                && matches!(arm_row.shows, primer_plan::Shows::Component { .. })
                && let Some(scope_id) = self.names.name(region.component, region.object)
            {
                scopes.push(primer_compile::words::quoted(scope_id)?);
            }
            if let Key::Row(val) = &step.key {
                let lit = match val {
                    Value::Text(s) => primer_compile::words::quoted(s)?,
                    Value::Number(n) => n.text(),
                    Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
                    Value::Duration(ms) if *ms >= 0 => {
                        if *ms > 0 && ms.checked_rem(1000) == Some(0) {
                            format!("{}s", ms.checked_div(1000).unwrap_or(0))
                        } else {
                            format!("{ms}ms")
                        }
                    }
                    _ => return None,
                };
                keys.push(lit);
            }
        }
        let key_suffix = if keys.is_empty() {
            String::new()
        } else {
            format!(" key={}", keys.join(", "))
        };
        let bare = format!("{base_id}{key_suffix}");
        let scoped = if scopes.is_empty() {
            None
        } else {
            let mut s = base_id;
            for scope in scopes {
                s.push_str(" in ");
                s.push_str(&scope);
            }
            s.push_str(&key_suffix);
            Some(s)
        };
        Some((bare, scoped))
    }

    pub(crate) fn probe_retrigger_args(
        &self,
        pre_dispatch: &StandaloneSession<'_>,
        dispatched: &StandaloneSession<'_>,
        mut_id: primer_plan::MutationId,
        ext: ExternId,
        action: &RetriggerAction,
    ) -> Option<Vec<Value>> {
        let mut probe = self.clone();
        let record = probe.record()?;
        let mut saved = record.save();
        let mrec = saved.mutations.get_mut(mut_id.index())?;
        mrec.out.clear();
        mrec.waiting.clear();

        let router_slot = probe.plan.tables().router.map(|r| r.slot.index());
        if let (Some(r_pre), Some(r0)) = (pre_dispatch.record(), dispatched.record()) {
            let slots_pre = r_pre.state().slots();
            let slots0 = r0.state().slots();
            for (idx, slot) in saved.slots.iter_mut().enumerate() {
                if Some(idx) == router_slot {
                    continue;
                }
                if matches!(
                    (slots_pre.get(idx), slots0.get(idx), &*slot),
                    (
                        Some(Value::Bool(false)),
                        Some(Value::Bool(true)),
                        Value::Bool(true)
                    )
                ) {
                    *slot = Value::Bool(false);
                }
            }
        }

        let loaded = Record::load(probe.plan, saved).ok()?;
        let mask = nux_machine::QueryMask {
            clear_pending_mutation: Some(mut_id),
            ..nux_machine::QueryMask::NONE
        };
        let (fresh_view, effects) = nux_machine::view_with_masked_queries(
            probe.plan,
            &loaded,
            probe.view(),
            probe.environment.clone(),
            mask,
        )
        .ok()?;
        probe.device.alive.copy = Some(loaded);
        probe.device.alive.view = fresh_view;
        probe.engine.apply(&effects).ok()?;
        probe.engine.follow(&probe.device.alive.view);
        let before = probe.calls_made.len();
        match action {
            RetriggerAction::Tap(el) => {
                if probe.is_element_disabled(el) {
                    return None;
                }
                probe.tap_element(el).ok()?;
            }
            RetriggerAction::TypeEnter(el) => {
                if probe.is_element_disabled(el) {
                    return None;
                }
                probe.type_element(el, &Typed::Enter).ok()?;
            }
            RetriggerAction::TypeText { element, text } => {
                let (on, instance) = probe.there(element).ok()?;
                let path = path_of(on);
                if probe.control_is_disabled(instance, &path, on.view, on.object) {
                    return None;
                }
                let most = probe
                    .plan
                    .tables()
                    .islands
                    .iter()
                    .find(|island| island.component == on.view && island.object == on.object)
                    .map(|island| island.maxlength)?;
                let kept = primer_plan::field::kept(text, most);
                probe
                    .tapped(
                        instance,
                        on.view,
                        path,
                        on.object,
                        &element.id,
                        CHANGE,
                        vec![Value::Text(kept)],
                    )
                    .ok()?;
                probe.tell_settings().ok()?;
            }
            RetriggerAction::Select { element, value } => {
                if probe.is_element_disabled(element) {
                    return None;
                }
                probe.select_element(element, value).ok()?;
            }
        }
        probe
            .calls_made
            .get(before..)?
            .iter()
            .find(|(_, called_ext, _)| one_declaration(probe.plan, ext, *called_ext))
            .map(|(_, _, args)| args.clone())
    }

    fn resolve_does_root_actions(
        &self,
        instance: Instance,
        path: &[Step],
        leaf_component: ComponentId,
        initial_does: &[primer_plan::Does],
        out: &mut Vec<primer_plan::ActionId>,
    ) {
        let t = self.plan.tables();
        let expand_to_action_props =
            |comp_id: ComponentId, does_list: &[primer_plan::Does]| -> std::collections::BTreeSet<u16> {
                let mut props = std::collections::BTreeSet::new();
                let Some(comp) = t.components.get(comp_id.index()) else {
                    return props;
                };
                for &d in does_list {
                    match d {
                        primer_plan::Does::Prop(p) => {
                            props.insert(p);
                        }
                        primer_plan::Does::Action(ca_pos) => {
                            if let Some(ca_id) = comp.actions.nth(u32::from(ca_pos))
                                && let Some(ca_row) = t.component_actions.get(ca_id.index())
                                && let Some(body) = t.body(ca_row.body)
                            {
                                for instr in body {
                                    if let primer_plan::Instr::CallProp(p) = instr {
                                        props.insert(*p);
                                    }
                                }
                            }
                        }
                    }
                }
                props
            };

        // Walk `path` top-down to record each step's caller component, caller
        // frame index, and `ArmPropId` rows (handling both normal component
        // uses and `RegionKind::Children` slots).
        struct Frame {
            caller_comp: ComponentId,
            caller_frame: Option<usize>,
            props: primer_plan::Rows<primer_plan::ArmPropId>,
        }
        let mut frames: Vec<Frame> = Vec::with_capacity(path.len());
        let mut slot_stack: Vec<Option<(primer_plan::SlotFill, ComponentId, Option<usize>)>> =
            Vec::with_capacity(path.len());
        for (idx, step) in path.iter().enumerate() {
            let Some(region) = t.regions.get(step.region.index()) else {
                return;
            };
            let prev_frame = idx.checked_sub(1);
            if region.kind == primer_plan::RegionKind::Children {
                let Some(Some((sf, caller_comp, caller_frame))) =
                    prev_frame.and_then(|p| slot_stack.get(p).copied())
                else {
                    return;
                };
                frames.push(Frame {
                    caller_comp,
                    caller_frame,
                    props: sf.props,
                });
                let next_slot = caller_frame.and_then(|c| slot_stack.get(c).copied()).flatten();
                slot_stack.push(next_slot);
            } else {
                let arm_id = match step.key {
                    Key::Arm(arm) => region.arms.nth(arm),
                    Key::Row(_) => region.arms.nth(0),
                };
                let Some(arm_row) = arm_id.and_then(|id| t.arms.get(id.index())) else {
                    return;
                };
                let primer_plan::Shows::Component { props, .. } = arm_row.shows else {
                    return;
                };
                frames.push(Frame {
                    caller_comp: region.component,
                    caller_frame: prev_frame,
                    props,
                });
                slot_stack.push(
                    arm_row
                        .slot
                        .map(|sf| (sf, region.component, prev_frame)),
                );
            }
        }

        let mut prop_indices = expand_to_action_props(leaf_component, initial_does);
        let mut cur_frame = frames.len().checked_sub(1);
        while let Some(f_idx) = cur_frame {
            if prop_indices.is_empty() {
                return;
            }
            let Some(frame) = frames.get(f_idx) else {
                return;
            };
            let mut parent_does = Vec::new();
            for &p in &prop_indices {
                if let Some(ap_id) = frame.props.nth(u32::from(p))
                    && let Some(ap_row) = t.arm_props.get(ap_id.index())
                    && let primer_plan::ArmPropFill::Action { does, .. } = ap_row.fill
                {
                    parent_does.push(does);
                }
            }
            prop_indices = expand_to_action_props(frame.caller_comp, &parent_does);
            cur_frame = frame.caller_frame;
        }

        if prop_indices.is_empty() {
            return;
        }
        let Some(record) = self.record() else {
            return;
        };
        let Some(on_stack) = record.stack().into_iter().find(|on| on.instance == instance) else {
            return;
        };
        match on_stack.shown {
            MachineShown::Route(rid) => {
                if let Some(route) = t.routes.get(rid.index()) {
                    for p in prop_indices {
                        if let Some(rp_id) = route.props.nth(u32::from(p))
                            && let Some(rp_row) = t.route_props.get(rp_id.index())
                            && let primer_plan::Fill::Action { action, .. } = rp_row.fill
                            && !out.contains(&action)
                        {
                            out.push(action);
                        }
                    }
                }
            }
            MachineShown::Entry(srid) => {
                if let Some(route) = t.stack_routes.get(srid.index()) {
                    for p in prop_indices {
                        if let Some(sp_id) = route.props.nth(u32::from(p))
                            && let Some(sp_row) = t.stack_props.get(sp_id.index())
                            && let primer_plan::Fill::Action { action, .. } = sp_row.fill
                            && !out.contains(&action)
                        {
                            out.push(action);
                        }
                    }
                }
            }
        }
    }

    /// Resolves the root `ActionId`(s) directly wired to a scene/gesture `Act`
    /// evaluated against the pre-dispatch session state.
    pub(crate) fn step_root_actions(&self, act: &Act) -> Vec<primer_plan::ActionId> {
        let mut out = Vec::new();
        let t = self.plan.tables();

        let (element, events): (Option<&Element>, &[&str]) = match act {
            Act::Tap(el) | Act::Press(el) | Act::TapTwice(el) => (Some(el), &[TAP, CHANGE]),
            Act::Type {
                element,
                typed: Typed::Text(_),
            } => (Some(element), &[CHANGE]),
            Act::Type {
                element,
                typed: Typed::Enter,
            } => (Some(element), &[SUBMIT]),
            Act::Select { element, .. } | Act::Slide { element, .. } => (Some(element), &[CHANGE]),
            Act::Blur(el) => (Some(el), &[primer_plan::BLUR_EVENT]),
            Act::SwipeElement { element, direction, .. } => {
                let ev: &[&str] = match direction {
                    SwipeDirection::Left => &["swipeleft"],
                    SwipeDirection::Right => &["swiperight"],
                    SwipeDirection::Up => &["swipeup"],
                    SwipeDirection::Down => &["swipedown"],
                };
                (Some(element), ev)
            }
            _ => (None, &[]),
        };
        if let Some(el) = element
            && let Ok((on, instance)) = self.there(el)
        {
            let path = path_of(on);
            let does: Vec<primer_plan::Does> = t
                .handlers
                .iter()
                .filter(|h| {
                    h.component == on.view
                        && h.object == on.object
                        && events.iter().any(|ev| t.string(h.event) == Some(*ev))
                })
                .map(|h| h.does)
                .collect();
            self.resolve_does_root_actions(instance, &path, on.view, &does, &mut out);
        }

        match act {
            Act::Focus(el) => {
                if let Ok((on, instance)) = self.there(el) {
                    let path = path_of(on);
                    if !self.control_is_disabled(instance, &path, on.view, on.object) {
                        let next = (instance, path, on.view, on.object);
                        if self.focused.as_ref() != Some(&next)
                            && let Some((pi, ref pp, pc, po)) = self.focused
                        {
                            let does: Vec<primer_plan::Does> = t
                                .handlers
                                .iter()
                                .filter(|h| {
                                    h.component == pc
                                        && h.object == po
                                        && t.string(h.event) == Some(primer_plan::BLUR_EVENT)
                                })
                                .map(|h| h.does)
                                .collect();
                            self.resolve_does_root_actions(pi, pp, pc, &does, &mut out);
                        }
                    }
                }
            }
            Act::PressKey(key) if key == "Escape" => {
                if let Some(ov) = self.mounted_overlays.iter().rev().find(|m| m.anchor_live)
                    && let Some(h_id) = ov.dismiss
                    && let Some(handler) = t.handlers.get(h_id.index())
                {
                    self.resolve_does_root_actions(
                        ov.instance,
                        &ov.path,
                        ov.component,
                        &[handler.does],
                        &mut out,
                    );
                } else if let Some((fi, ref fp, fc, fo)) = self.focused {
                    let does: Vec<primer_plan::Does> = t
                        .handlers
                        .iter()
                        .filter(|h| {
                            h.component == fc
                                && h.object == fo
                                && t.string(h.event) == Some("keydown")
                        })
                        .map(|h| h.does)
                        .collect();
                    self.resolve_does_root_actions(fi, fp, fc, &does, &mut out);
                }
            }
            Act::PressKey(_) => {
                if let Some((fi, ref fp, fc, fo)) = self.focused {
                    let does: Vec<primer_plan::Does> = t
                        .handlers
                        .iter()
                        .filter(|h| {
                            h.component == fc
                                && h.object == fo
                                && t.string(h.event) == Some("keydown")
                        })
                        .map(|h| h.does)
                        .collect();
                    self.resolve_does_root_actions(fi, fp, fc, &does, &mut out);
                }
            }
            Act::Swipe | Act::SwipeBack => {
                let swipe_res = if matches!(act, Act::Swipe) {
                    self.swipe_action()
                } else {
                    self.swipe_back_action()
                };
                if let Ok(SwipeDoes::Presses { instance, handler }) = swipe_res
                    && let Some(h_row) = t.handlers.get(handler.index())
                {
                    self.resolve_does_root_actions(
                        instance,
                        &[],
                        h_row.component,
                        &[h_row.does],
                        &mut out,
                    );
                }
            }
            _ => {}
        }

        out
    }

    pub(crate) fn ui_regression_assertions(
        &self,
        after_reply: &StandaloneSession<'_>,
        pending_mask: nux_machine::QueryMask,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let Some(before_rec) = self.record() else {
            return out;
        };
        let Ok((masked_view, effects)) = nux_machine::view_with_masked_queries(
            self.plan,
            before_rec,
            self.view(),
            self.environment.clone(),
            pending_mask,
        ) else {
            return out;
        };
        let mut masked_engine = self.engine.clone();
        if masked_engine.apply(&effects).is_err() {
            return out;
        }
        let before_named =
            self.live_named_elements_in(&masked_view, &masked_engine);
        let after_named =
            after_reply.live_named_elements_in(after_reply.view(), &after_reply.engine);

        // 1. Newly appeared named elements -> `expect missing <sel>`
        for (key, (bare, scoped, _)) in &after_named {
            if !before_named.contains_key(key) {
                out.push(format!("expect missing {bare}"));
                if let Some(sc) = scoped {
                    out.push(format!("expect missing {sc}"));
                }
            }
        }
        // 2. Disappeared named elements (not solely pending-gated) -> `expect has <sel>`
        for (key, (bare, scoped, _)) in &before_named {
            if !after_named.contains_key(key) {
                out.push(format!("expect has {bare}"));
                if let Some(sc) = scoped {
                    out.push(format!("expect has {sc}"));
                }
            }
        }
        // 3. Text changes on surviving named elements -> `expect text <sel> == "..."`
        for (key, (bare, scoped, before_text)) in &before_named {
            if let Some((_, _, after_text)) = after_named.get(key)
                && before_text != after_text
                && let Some(quoted) = primer_compile::words::quoted(before_text)
            {
                out.push(format!("expect text {bare} == {quoted}"));
                if let Some(sc) = scoped {
                    out.push(format!("expect text {sc} == {quoted}"));
                }
            }
        }
        out
    }

    fn live_named_elements_in(
        &self,
        view: &View,
        engine: &Engine,
    ) -> std::collections::BTreeMap<String, (String, Option<String>, String)> {
        const PROP_TEXT_RUN_TEXT: u16 = 268;
        const PROP_TEXT_INPUT_TEXT: u16 = 817;

        let mut map = std::collections::BTreeMap::new();
        let Some((top_instance, Some(top_comp))) = self.on_top() else {
            return map;
        };
        let Some(scene) = engine.scene(top_instance) else {
            return map;
        };
        let tables = self.plan.tables();

        // Collect live components using `view` (not `self.view()`), mirroring `live_top_components`.
        let mut components = vec![(Vec::new(), top_comp)];
        if let Some(held) = view.of(top_instance) {
            let mut slot_comps: Vec<Option<(ComponentId, Option<u32>)>> =
                Vec::with_capacity(held.nested.len());
            let mut node_live: Vec<bool> = Vec::with_capacity(held.nested.len());
            for (idx, entry) in held.nested.iter().enumerate() {
                let parent_slot = entry
                    .parent
                    .and_then(|p| slot_comps.get(p as usize).copied().flatten());
                let parent_is_live = entry
                    .parent
                    .is_none_or(|p| node_live.get(p as usize).copied().unwrap_or(false));
                let step_live = if !parent_is_live {
                    false
                } else {
                    match &entry.step.key {
                        Key::Row(_) => true,
                        Key::Arm(arm) => {
                            let parent_state = match entry.parent {
                                None => held.state.as_ref(),
                                Some(p) => held.nested.get(p as usize).map(|n| &n.state),
                            };
                            tables.regions.get(entry.step.region.index()).is_some_and(|region| {
                                if matches!(
                                    region.kind,
                                    primer_plan::RegionKind::Use | primer_plan::RegionKind::Children
                                ) {
                                    true
                                } else {
                                    tables
                                        .components
                                        .get(region.component.index())
                                        .and_then(|c| entry.step.region.0.checked_sub(c.regions.start))
                                        .and_then(|off| usize::try_from(off).ok())
                                        .and_then(|off| parent_state?.showing.get(off).copied().flatten())
                                        == Some(*arm)
                                }
                            })
                        }
                    }
                };
                node_live.push(step_live);
                let resolved = tables.regions.get(entry.step.region.index()).and_then(|region| {
                    if region.kind == primer_plan::RegionKind::Children {
                        let (slot_comp, caller) = parent_slot?;
                        let next_slot = caller
                            .and_then(|c| slot_comps.get(c as usize).copied().flatten());
                        Some((slot_comp, next_slot))
                    } else {
                        let arm = match entry.step.key {
                            Key::Arm(arm) => region.arms.nth(arm)?,
                            Key::Row(_) => region.arms.nth(0)?,
                        };
                        let arm_row = tables.arms.get(arm.index())?;
                        let primer_plan::Shows::Component { component, .. } = arm_row.shows else {
                            return None;
                        };
                        let next_slot = arm_row.slot.map(|fill| (fill.component, entry.parent));
                        Some((component, next_slot))
                    }
                });
                slot_comps.push(resolved.and_then(|(_, slot)| slot));
                if !step_live {
                    continue;
                }
                let Some((comp, _)) = resolved else {
                    continue;
                };
                let mut path = Vec::new();
                let mut cur = Some(idx);
                while let Some(pos) = cur {
                    let Some(node) = held.nested.get(pos) else {
                        break;
                    };
                    path.push(node.step.clone());
                    cur = node.parent.map(|p| p as usize);
                }
                path.reverse();
                components.push((path, comp));
            }
        }

        let made_id_for = |path: &[Step], comp: ComponentId, object: ObjectId| -> Option<u64> {
            let (el_id, pos) = self.plan.made_object(comp, object)?;
            let (_, state) = node_at(view, top_instance, path)?;
            let first = if let Some(before) = self.plan.instance_place(el_id) {
                state.made_with.and_then(|base| base.checked_add(before))
            } else if let Some((arm, before)) = self.plan.element_place(el_id) {
                tables.arms.get(arm.index()).and_then(|arm_row| {
                    let region_row = tables.regions.get(arm_row.region.index())?;
                    let comp_row = tables.components.get(comp.index())?;
                    let reg_offset =
                        usize::try_from(arm_row.region.0.checked_sub(comp_row.regions.start)?)
                            .ok()?;
                    let arm_pos = arm.0.checked_sub(region_row.arms.start)?;
                    if state.showing.get(reg_offset).copied().flatten() != Some(arm_pos) {
                        return None;
                    }
                    state
                        .made
                        .get(reg_offset)
                        .copied()
                        .flatten()?
                        .checked_add(before)
                })
            } else {
                None
            };
            first.and_then(|base| base.checked_add(u64::from(pos)))
        };

        type ArtboardParents<'s> = (&'s [Step], std::collections::BTreeMap<u64, Option<u64>>);
        let mut parent_by_artboard: Vec<ArtboardParents<'_>> = Vec::new();
        for made in &scene.made {
            if !engine.live(top_instance, &made.at) {
                continue;
            }
            let at = made.at.as_slice();
            let entry = match parent_by_artboard.iter().position(|(p, _)| *p == at) {
                Some(idx) => parent_by_artboard.get_mut(idx),
                None => {
                    parent_by_artboard.push((at, std::collections::BTreeMap::new()));
                    parent_by_artboard.last_mut()
                }
            };
            if let Some((_, parents)) = entry {
                parents.insert(made.id, made.parent);
            }
        }

        let is_descendant_made = |at: &[Step], node_id: u64, ancestor_id: u64| -> bool {
            let Some((_, parents)) = parent_by_artboard.iter().find(|(p, _)| *p == at) else {
                return false;
            };
            let mut cur = Some(node_id);
            for _ in 0..128 {
                let Some(id) = cur else {
                    return false;
                };
                if id == ancestor_id {
                    return true;
                }
                cur = parents.get(&id).copied().flatten();
            }
            false
        };

        for (path, comp) in &components {
            let engine_path = physical_path(tables, path);
            for (object, id) in self.names.of_component(*comp) {
                if !self.object_live_in_view(view, top_instance, path, *comp, object) {
                    continue;
                }
                let Some((bare, scoped)) = self.format_live_selector(path, id) else {
                    continue;
                };
                let mut text_parts: Vec<String> = Vec::new();
                if let Some(root_made) = made_id_for(path, *comp, object) {
                    for made in &scene.made {
                        if !engine.live(top_instance, &made.at)
                            || made.at.as_slice() != engine_path.as_slice()
                        {
                            continue;
                        }
                        if !is_descendant_made(&engine_path, made.id, root_made) {
                            continue;
                        }
                        for (prop, val) in &made.properties {
                            if (*prop == PROP_TEXT_RUN_TEXT || *prop == PROP_TEXT_INPUT_TEXT)
                                && let CommandValue::Text(s) = val
                                && !s.is_empty()
                            {
                                text_parts.push(s.clone());
                            }
                        }
                    }
                }
                let key = scoped.as_deref().unwrap_or(bare.as_str()).to_owned();
                map.insert(key, (bare, scoped, text_parts.join(" ")));
            }
        }
        map
    }

    pub(crate) fn resolve_reply(&self, ext: ExternId, reply: &ReplyParts) -> Option<Reply> {
        let call = self.oldest_out(ext)?;
        match reply {
            ReplyParts::Fields(fields) => Some(Reply::Value(fields.clone())),
            ReplyParts::One(value) => Some(Reply::Value(vec![value.clone()])),
            ReplyParts::Written(written) => {
                let t = self.plan.tables();
                let record = self.record()?;
                match waiting_type(t, record, call) {
                    Some(WaitingTy::Send(ty)) => t.reply_taken_as(ty, written).map(Reply::Value),
                    Some(WaitingTy::Read(ty)) => Some(
                        t.reply_taken_as(ty, written)
                            .map_or_else(|| Reply::Failure(MachineFailure::shape()), Reply::Value),
                    ),
                    None => Some(Reply::Failure(MachineFailure::shape())),
                }
            }
        }
    }

    pub(crate) fn oldest_out(&self, ext: ExternId) -> Option<nux_machine::CallId> {
        let record = self.record()?;
        let sends = record
            .mutations()
            .iter()
            .flat_map(|held| &held.out)
            .map(|out| (out.id, out.ext));
        let asks = self.asks.iter().map(|(id, ext)| (*id, *ext));
        sends
            .chain(asks)
            .filter(|(_, at)| one_declaration(self.plan, ext, *at))
            .min_by_key(|(id, _)| id.counter)
            .map(|(id, _)| id)
    }

    fn out_names(&self) -> Vec<String> {
        let Some(record) = self.record() else {
            return Vec::new();
        };
        let mut out: Vec<_> = record.mutations().iter().flat_map(|held| &held.out).collect();
        out.sort_by_key(|out| out.id.counter);
        out.iter().map(|out| extern_name(self.plan, out.ext)).collect()
    }

    fn reply(&mut self, ext: ExternId, reply: &ReplyParts) -> Result<(), Vec<String>> {
        let Some(call) = self.oldest_out(ext) else {
            return Err(self.no_call_lines());
        };
        let reply = match reply {
            ReplyParts::Fields(fields) => Reply::Value(fields.clone()),
            ReplyParts::One(value) => Reply::Value(vec![value.clone()]),
            ReplyParts::Written(written) => {
                let t = self.plan.tables();
                let record = self.record().ok_or_else(|| self.no_call_lines())?;
                match waiting_type(t, record, call) {
                    Some(WaitingTy::Send(ty)) => Reply::Value(
                        t.reply_taken_as(ty, written).ok_or_else(|| {
                            vec![format!(
                                "answer does not fit what `{}` expects",
                                extern_name(self.plan, ext)
                            )]
                        })?,
                    ),
                    Some(WaitingTy::Read(ty)) => t
                        .reply_taken_as(ty, written)
                        .map_or_else(|| Reply::Failure(MachineFailure::shape()), Reply::Value),
                    None => Reply::Failure(MachineFailure::shape()),
                }
            }
        };
        if let Some(event) = self.event_envelope(EventKind::Reply { call, reply }) {
            self.deliver(event)?;
        }
        Ok(())
    }

    pub(crate) fn reply_raw(
        &mut self,
        call: nux_machine::CallId,
        reply: Reply,
    ) -> Result<(), Vec<String>> {
        if let Some(event) = self.event_envelope(EventKind::Reply { call, reply }) {
            self.deliver(event)?;
        }
        self.tell_settings()
    }

    pub(crate) fn fail_call(
        &mut self,
        ext: ExternId,
        code: usize,
        reason: &str,
        message: &str,
    ) -> Result<(), Vec<String>> {
        let Some(call) = self.oldest_out(ext) else {
            return Err(self.no_call_lines());
        };
        let codes = [
            FailureCode::Offline,
            FailureCode::Timeout,
            FailureCode::Refused,
            FailureCode::Shape,
            FailureCode::Error,
        ];
        let code = codes.get(code).copied().unwrap_or(FailureCode::Error);
        let failure = MachineFailure {
            code,
            reason: reason.to_owned(),
            message: message.to_owned(),
        };
        if let Some(event) = self.event_envelope(EventKind::Reply {
            call,
            reply: Reply::Failure(failure),
        }) {
            self.deliver(event)?;
        }
        self.tell_settings()
    }

    fn no_call_lines(&self) -> Vec<String> {
        if !self.started() {
            return self.no_experience_lines();
        }
        if let Some(ending) = self.ended() {
            return vec![describe_ending(&ending)];
        }
        let out = self.out_names();
        if out.is_empty() {
            vec!["no send is out waiting for an answer".to_owned()]
        } else {
            vec![format!("the sends out are of {}", listed(&out))]
        }
    }

    fn derives_now(&self) -> Option<Record> {
        let record = self.record()?;
        let now = record.now()?;
        if now >= self.clock || record.entry().is_none() || record.ended().is_some() {
            return None;
        }
        let mut saved = record.save();
        saved.now = Some(self.clock);
        Record::load(self.plan, saved).ok()
    }

    fn reach(&self, read: &StateRead, empty: Option<&Value>) -> ReachResult {
        let Some(record) = self.record() else {
            return ReachResult::Gone;
        };
        let at_clock = match read.row {
            RootRow::Derive(_) => self.derives_now(),
            RootRow::Slot(_) | RootRow::Mutation(_) | RootRow::Read(_) => None,
        };
        let state = at_clock.as_ref().map_or_else(|| record.state(), Record::state);
        let held;
        let root = match read.row {
            RootRow::Slot(slot) => state.slots().get(slot.index()),
            RootRow::Derive(derive) => state.derives().get(derive.index()),
            RootRow::Mutation(mutation) => {
                held = record.mutations().get(mutation.index()).map(|held| match &held.value {
                    Some(value) => Value::Some(Box::new(value.clone())),
                    None => Value::None,
                });
                held.as_ref()
            }
            RootRow::Read(asked) => {
                held = record
                    .reads()
                    .get(asked.index())
                    .and_then(|held| held.value.clone().or_else(|| empty.cloned()));
                held.as_ref()
            }
        };
        let Some(mut value) = root else {
            return ReachResult::Gone;
        };
        for (at, part) in read.path.iter().enumerate() {
            if let Value::Some(inner) = value {
                value = inner;
            }
            let next = match (part, value) {
                (_, Value::None) => return ReachResult::NoneAt(at),
                (ReadPart::Field { at: field, .. } | ReadPart::Key { at: field, .. }, Value::Record(fields)) => {
                    fields.get(*field as usize)
                }
                (ReadPart::Item(item), Value::List(items)) => match items.get(*item as usize) {
                    Some(next) => Some(next),
                    None => return ReachResult::PastEnd { at, items: items.len() },
                },
                _ => None,
            };
            let Some(next) = next else {
                return ReachResult::Gone;
            };
            value = next;
        }
        ReachResult::Value(value.clone())
    }

    fn answered_now(&self, row: HostRow, empty: &Value) -> Value {
        let known = self.device.known();
        let value = match row {
            HostRow::Resource(resource) => match known.resources.get(resource.index()).map(|h| &h.state) {
                Some(ResourceState::Ready(value)) => Some(value),
                _ => None,
            },
            HostRow::Fact(fact) => known.facts.get(fact.index()).map(|h| &h.value),
            HostRow::Read(_) => None,
        };
        value.unwrap_or(empty).clone()
    }

    fn still_asked(&self) -> Vec<(String, String, Option<Shown>)> {
        let Some(record) = self.record() else {
            return Vec::new();
        };
        let tables = self.plan.tables();
        record
            .reads()
            .iter()
            .enumerate()
            .filter(|(_, read)| read.out.is_some())
            .filter_map(|(at, _)| {
                let id = ReadId(u32::try_from(at).ok()?);
                let row = tables.read(id)?;
                let source = tables.externs.get(row.source.index())?;
                let value = tables
                    .read_answer(id)
                    .and_then(|ty| written_value(self.plan, ty));
                Some((named(self.plan, row.name), named(self.plan, source.name), value))
            })
            .collect()
    }

    fn open_lines(&self) -> Vec<String> {
        let top = self.top_route();
        let owed = self.owed_names();
        let mut lines = vec![match top {
            Some(route) => format!("the route on top is `{route}`"),
            None if owed.is_empty() => "nothing is showing, and the Experience owes nothing".to_owned(),
            None => format!("nothing is showing, and the Experience owes {}", listed(&owed)),
        }];
        if !self.device.is_open() {
            lines.push(
                "an Experience is open on the person's device and the app is closed, so nothing runs until `app opens`"
                    .to_owned(),
            );
            lines.push("write `app opens` first, then expect what the person sees".to_owned());
        }
        lines
    }

    fn live_top_properties(&self) -> Vec<TestedProperty> {
        live_top_properties_in(self.plan, self.names, self.view(), &self.engine, self.on_top())
            .into_iter()
            .filter_map(|prop| {
                Some(TestedProperty {
                    path: prop.path,
                    component: prop.component,
                    object: prop.object,
                    key: prop.key,
                    value: TestedValue::from_plan(&prop.value)?,
                })
            })
            .collect()
    }
}

pub(crate) enum WaitingTy {
    Send(TypeId),
    Read(TypeId),
}

pub(crate) fn waiting_type(t: &primer_plan::Tables, record: &Record, call: nux_machine::CallId) -> Option<WaitingTy> {
    let sent = record.mutations().iter().enumerate().find_map(|(m, held)| {
        held.out
            .iter()
            .any(|out| out.id == call)
            .then(|| t.mutations.get(m).map(|row| WaitingTy::Send(row.ty)))
            .flatten()
    });
    sent.or_else(|| {
        let read = ReadId(u32::try_from(record.reads().iter().position(|held| held.out == Some(call))?).ok()?);
        Some(WaitingTy::Read(t.read_answer(read)?))
    })
}

fn written_value(plan: &Plan, ty: TypeId) -> Option<Shown> {
    let tables = plan.tables();
    match tables.types.get(ty.index())? {
        TypeKind::Enum { values } => values
            .iter()
            .next()
            .and_then(|row| tables.enum_values.get(row.index()))
            .map(|row| Shown::Enum(named(plan, row.name))),
        TypeKind::Number => Some(Shown::Number("0".to_owned())),
        TypeKind::Boolean => Some(Shown::Bool(false)),
        TypeKind::Text => Some(Shown::Text(String::new())),
        TypeKind::Optional(_) => Some(Shown::None),
        _ => None,
    }
}

fn known_holds(known: &Known, item: &KnownItem) -> bool {
    match item {
        KnownItem::Resource { resource, state, .. } => known
            .resources
            .get(resource.index())
            .is_some_and(|held| held.state == *state),
        KnownItem::Fact { fact, value, .. } => {
            let held = match fact {
                KnownFact::Here => Some(&known.here),
                KnownFact::Clear => Some(&known.clear),
                KnownFact::Fact(id) => known.facts.get(id.index()),
            };
            held.is_some_and(|held| held.value == *value)
        }
    }
}

fn copy_news_at(
    kept: Option<&(Known, Vec<(Moment, KnownItem)>)>,
    now_known: &Known,
    record: Option<&Record>,
    at: Moment,
) -> Vec<KnownItem> {
    let Some(copy) = record else {
        return Vec::new();
    };
    let mut snapshot = match kept {
        Some((before, items)) => {
            let mut k = before.clone();
            for (when, item) in items {
                if *when <= at {
                    k.learn(item.clone());
                }
            }
            k
        }
        None => now_known.clone(),
    };
    // She is not here during closed-app catch-up.
    snapshot.here.value = Value::Bool(false);
    nux_machine::news_of(&snapshot, copy.known())
}

fn path_of(on: &ElementOn) -> Vec<Step> {
    on.within
        .iter()
        .map(|within| Step {
            region: within.region,
            key: match &within.key {
                WithinKey::Arm(arm) => Key::Arm(*arm),
                WithinKey::Row(key) => Key::Row(key.to_value()),
            },
        })
        .collect()
}

fn format_row_key_value(value: &Value) -> String {
    match value {
        Value::Text(t) => RowKeyLiteral::Text(t.to_string()).format_primer(),
        Value::Number(n) => RowKeyLiteral::number(n.get())
            .map_or_else(|| format!("{}", n.get()), |k| k.format_primer()),
        Value::Bool(b) => RowKeyLiteral::Bool(*b).format_primer(),
        Value::Duration(ms) => RowKeyLiteral::Duration(*ms).format_primer(),
        Value::Moment(ms) => format!("moment({ms})"),
        other => format!("{other:?}"),
    }
}

fn describe_missing_row_key(
    view: &View,
    instance: Instance,
    element_id: &str,
    parent_path: &[Step],
    region: RegionId,
    want: &Value,
) -> String {
    let want_text = format_row_key_value(want);
    let present: Vec<String> = view
        .of(instance)
        .and_then(|held| {
            let parent = if parent_path.is_empty() {
                None
            } else {
                node_at(view, instance, parent_path)?.0
            };
            Some(
                held.nested
                    .iter()
                    .filter(|n| n.parent == parent && n.step.region == region)
                    .filter_map(|n| match &n.step.key {
                        Key::Row(k) => Some(format!("`{}`", format_row_key_value(k))),
                        Key::Arm(_) => None,
                    })
                    .collect(),
            )
        })
        .unwrap_or_default();
    if present.is_empty() {
        format!(
            "`{element_id}` with `key={want_text}` is not there: the `for` list has no rows"
        )
    } else {
        format!(
            "`{element_id}` with `key={want_text}` is not there: no row has key `{want_text}` (present keys: {})",
            present.join(", ")
        )
    }
}

fn describe_under(element: &str, side: &IfSide, showing: Option<u32>) -> String {
    let (condition, file, line, otherwise, case) = if side.chain.is_empty() {
        (
            side.condition.as_str(),
            side.file.as_str(),
            side.line,
            side.case.is_none() && side.arm != 0,
            side.case.as_deref(),
        )
    } else {
        let above = showing
            .filter(|arm| *arm < side.arm)
            .and_then(|arm| side.chain.get(usize::try_from(arm).ok()?));
        let own = usize::try_from(side.arm)
            .ok()
            .and_then(|arm| side.chain.get(arm));
        match (above, own) {
            (Some((condition, line)), _) | (None, Some((condition, line))) => {
                (condition.as_str(), side.file.as_str(), *line, above.is_some(), None)
            }
            (None, None) => (side.condition.as_str(), side.file.as_str(), side.line, true, None),
        }
    };
    let at = format!("{file}:{line}");
    if let Some(case) = case {
        format!("`{element}` is not there: it is under the case `{case}` of `match {condition}` at {at}, and another case holds")
    } else if otherwise {
        format!("`{element}` is not there: it is on the `else` of `if {condition}` at {at}, and `{condition}` is true")
    } else {
        format!("`{element}` is not there: it is under `if {condition}` at {at}, and `{condition}` is false")
    }
}

fn environment_of(now: &Environment, given: &TestSettings) -> Option<Environment> {
    if given.dark.is_none() && given.text_size.is_none() && given.reduce_motion.is_none() {
        return None;
    }
    let mut told = now.clone();
    if let Some(dark) = given.dark {
        told.dark = dark;
    }
    if let Some(size) = given.text_size.and_then(Number::new) {
        told.text_size = size;
    }
    if let Some(reduce) = given.reduce_motion {
        told.reduce_motion = reduce;
    }
    (told != *now).then_some(told)
}

fn set_settings(given: &mut TestSettings, act: &Act) {
    match act {
        Act::Size { width, height } => given.size = Some((*width, *height)),
        Act::Scheme { dark } => given.dark = Some(*dark),
        Act::Motion { reduce } => given.reduce_motion = Some(*reduce),
        Act::TextSize(size) => given.text_size = Some(*size),
        _ => {}
    }
}

fn element_of(act: &Act) -> Option<&Element> {
    match act {
        Act::Tap(element)
        | Act::TapTwice(element)
        | Act::Press(element)
        | Act::Focus(element)
        | Act::Blur(element)
        | Act::SwipeElement { element, .. }
        | Act::ScrollTo { element, .. }
        | Act::Type { element, .. }
        | Act::Slide { element, .. }
        | Act::Select { element, .. }
        | Act::ExpectText { element, .. }
        | Act::ExpectHas(element)
        | Act::ExpectMissing(element)
        | Act::ExpectFocused(Some(element)) => Some(element),
        _ => None,
    }
}

fn scroll_snap_info(plan: &Plan, component: ComponentId, object: ObjectId) -> Option<(u32, u32)> {
    let t = plan.tables();
    let element_id = t.elements.iter().enumerate().find_map(|(idx, el)| {
        if el.component != component {
            return None;
        }
        let id = primer_plan::ElementId(u32::try_from(idx).ok()?);
        let objs = t.element_objects_of(id)?;
        objs.first().is_some_and(|o| o.object == Some(object)).then_some(id)
    })?;
    let row = t.elements.get(element_id.index())?;
    let objs = t.element_objects_of(element_id)?;
    for (pos, obj) in (0u32..).zip(objs) {
        if obj.kind != 521 {
            continue;
        }
        let row_num = row.objects.start.saturating_add(pos);
        let mut snap_mode = 0u32;
        let mut direction = 1u32;
        if let Some(constants) = t.constants_of(row_num) {
            for c in constants {
                match (c.property, &c.value) {
                    (
                        primer_plan::property::app_keys::PROP_SCROLL_SNAP_MODE,
                        primer_plan::EngineValue::Unsigned(v),
                    ) => {
                        snap_mode = *v;
                    }
                    (722, primer_plan::EngineValue::Unsigned(d)) => {
                        direction = *d;
                    }
                    _ => {}
                }
            }
        }
        if snap_mode != primer_plan::property::app_keys::SCROLL_SNAP_NONE {
            return Some((snap_mode, direction));
        }
    }
    None
}

fn needs_screen_step(session: &StandaloneSession<'_>, act: &Act) -> Option<&'static str> {
    match act {
        Act::Scroll { .. } => Some("scroll"),
        Act::ScrollTo { element, .. } => {
            let is_snapped = session
                .there(element)
                .ok()
                .is_some_and(|(on, _)| scroll_snap_info(session.plan, on.view, on.object).is_some());
            if is_snapped { None } else { Some("scroll") }
        }
        Act::Flick { .. } => Some("flick"),
        Act::Drag { .. } => Some("drag"),
        Act::PullSheet { .. } => Some("pull sheet"),
        Act::SwipeElement {
            element,
            direction: SwipeDirection::Up | SwipeDirection::Down,
            ..
        } => {
            let event = match act {
                Act::SwipeElement {
                    direction: SwipeDirection::Up,
                    ..
                } => "swipeup",
                _ => "swipedown",
            };
            let t = session.plan.tables();
            let handled_or_snapped = session.there(element).ok().is_some_and(|(on, _)| {
                t.handlers.iter().any(|h| {
                    h.component == on.view && h.object == on.object && t.string(h.event) == Some(event)
                }) || scroll_snap_info(session.plan, on.view, on.object).is_some()
            });
            if handled_or_snapped { None } else { Some("swipe") }
        }
        _ => None,
    }
}

fn known_item_for(row: HostRow, value: &Value, now: Moment) -> Option<KnownItem> {
    match row {
        HostRow::Fact(fact) => Some(KnownItem::Fact {
            fact: KnownFact::Fact(fact),
            value: value.clone(),
            changed: now,
            became_true: (*value == Value::Bool(true)).then_some(now),
        }),
        HostRow::Resource(resource) => Some(KnownItem::Resource {
            resource,
            state: ResourceState::Ready(value.clone()),
            changed: now,
        }),
        HostRow::Read(_) => None,
    }
}

fn check_sent(
    session: &StandaloneSession<'_>,
    looked: &mut Looked,
    send: ExternId,
    compared: Option<&[SentValue]>,
    shapes: &[ShapeName],
    at: Since,
) -> Option<Vec<String>> {
    let plan = session.plan;
    let made_all = &session.sends_made;
    let (from, since) = looked.since_at(MadeKey::Send(extern_key(plan, send)), made_all.len(), at);
    let made: Vec<&Sent> = made_all
        .iter()
        .skip(from)
        .filter(|sent| one_declaration(plan, sent.send, send))
        .collect();
    let fields_of = |sent: &Sent| -> Vec<(String, Shown, bool)> {
        let carried = carried(plan, sent.send, &sent.fields);
        let cmp = compared.unwrap_or_default();
        let mut fields: Vec<(String, Shown, bool)> = carried
            .iter()
            .map(|at| {
                let differs = cmp
                    .iter()
                    .any(|field| field.parameter == at.name && !holds_field(plan, sent.send, &carried, field));
                (at.name.clone(), Shown::of(plan, at.ty, shapes, at.value), differs)
            })
            .collect();
        for field in cmp {
            if !carried.iter().any(|at| at.name == field.parameter)
                && !fields.iter().any(|(n, ..)| n == &field.parameter)
                && !holds_field(plan, sent.send, &carried, field)
            {
                fields.push((field.parameter.clone(), Shown::Unfit, true));
            }
        }
        fields
    };
    let holds = match (compared, made.as_slice()) {
        (Some(_), [one]) => fields_of(one).iter().all(|(_, _, differs)| !*differs),
        (Some(_), _) => false,
        (None, made) => made.is_empty(),
    };
    if holds {
        return None;
    }
    if made.is_empty() && !session.started() {
        return Some(session.no_experience_lines());
    }
    let name = extern_name(plan, send);
    let since_text = match since {
        Since::Start => "in this test".to_owned(),
        Since::Line { file, line } => format!("since {file}:{line}"),
    };
    let head = match made.len() {
        0 => format!("no send of `{name}` {since_text}"),
        1 => format!("1 send of `{name}` {since_text}:"),
        count => format!("{count} sends of `{name}` {since_text}:"),
    };
    let mut lines = vec![head];
    for sent in made {
        let fields = fields_of(sent);
        let written = joined_shown(fields.iter().map(|(n, v, _)| (Some(n.as_str()), v)), " = ");
        let differ: Vec<String> = fields
            .iter()
            .filter(|(_, _, d)| *d)
            .map(|(n, ..)| n.clone())
            .collect();
        let line = match differ.as_slice() {
            [] => format!("{name}({written})"),
            [one] => format!("{name}({written}), whose `{one}` differs"),
            _ => format!("{name}({written}), whose {} differ", listed(&differ)),
        };
        lines.push(line);
    }
    Some(lines)
}

const HAPTIC_INTENSITY_EPSILON: f64 = 1e-4;

fn check_haptic(
    session: &StandaloneSession<'_>,
    looked: &mut Looked,
    preset: Option<&str>,
    want_intensity: Option<f64>,
    expect_present: bool,
    at: Since,
) -> Option<Vec<String>> {
    let all = &session.haptics_made;
    let next = all.len();
    let (any_from, any_since) = looked.peek(&MadeKey::HapticAny);

    let (made, since): (Vec<&HapticMade>, Since) = if let Some(want_preset) = preset {
        let key = MadeKey::HapticPreset(want_preset.to_owned());
        let (preset_from, preset_since) = looked.peek(&key);
        let (from, since) = if preset_from > any_from || (preset_from == any_from && matches!(any_since, Since::Start)) {
            (preset_from, preset_since)
        } else {
            (any_from, any_since)
        };
        looked.advance(key, next, at);
        let matched = all
            .iter()
            .skip(from)
            .filter(|h| h.preset == want_preset)
            .collect();
        (matched, since)
    } else {
        let mut matched: Vec<&HapticMade> = Vec::new();
        let mut earliest_match_idx: Option<usize> = None;
        for (idx, h) in all.iter().enumerate() {
            let (p_from, _) = looked.peek(&MadeKey::HapticPreset(h.preset.clone()));
            if idx >= any_from.max(p_from) {
                if earliest_match_idx.is_none() {
                    earliest_match_idx = Some(idx);
                }
                matched.push(h);
            }
        }
        let since = match earliest_match_idx {
            Some(first_idx) => looked
                .from
                .iter()
                .filter(|(k, idx, _)| matches!(k, MadeKey::HapticAny | MadeKey::HapticPreset(_)) && *idx <= first_idx)
                .fold((any_from, any_since), |(best_idx, best_since), (_, idx, since)| {
                    if *idx >= best_idx { (*idx, since.clone()) } else { (best_idx, best_since) }
                })
                .1,
            None => looked
                .from
                .iter()
                .filter(|(k, _, _)| matches!(k, MadeKey::HapticAny | MadeKey::HapticPreset(_)))
                .fold((any_from, any_since), |(best_idx, best_since), (_, idx, since)| {
                    if *idx >= best_idx { (*idx, since.clone()) } else { (best_idx, best_since) }
                })
                .1,
        };
        looked.advance(MadeKey::HapticAny, next, at);
        (matched, since)
    };

    let holds = if expect_present {
        match made.as_slice() {
            [one] => match want_intensity {
                Some(want) => (f64::from(one.intensity) - want).abs() <= HAPTIC_INTENSITY_EPSILON,
                None => true,
            },
            _ => false,
        }
    } else {
        made.is_empty()
    };
    if holds {
        return None;
    }
    if made.is_empty() && !session.started() {
        return Some(session.no_experience_lines());
    }
    let since_text = match since {
        Since::Start => "in this test".to_owned(),
        Since::Line { file, line } => format!("since {file}:{line}"),
    };
    let head = match (preset, made.len()) {
        (Some(name), 0) => format!("no `{name}` haptic {since_text}"),
        (Some(name), 1) => format!("1 `{name}` haptic {since_text}:"),
        (Some(name), count) => format!("{count} `{name}` haptics {since_text}:"),
        (None, 0) => format!("no haptic {since_text}"),
        (None, 1) => format!("1 haptic {since_text}:"),
        (None, count) => format!("{count} haptics {since_text}:"),
    };
    let mut lines = vec![head];
    for h in made {
        lines.push(format!("haptic \"{}\" intensity={}", h.preset, h.intensity));
    }
    Some(lines)
}

fn check_called(
    session: &StandaloneSession<'_>,
    looked: &mut Looked,
    ext: ExternId,
    compared: Option<&[CalledValue]>,
    shapes: &[ShapeName],
    at: Since,
) -> Option<Vec<String>> {
    let plan = session.plan;
    let (from, since) = looked.since_at(MadeKey::Call(extern_key(plan, ext)), session.step_seq, at);
    let shown = |parameter: &str, path: &[String], value: &Value| match written_type(plan, ext, parameter, path, value) {
        Some(ty) => Shown::of(plan, ty, shapes, value),
        None => Shown::Unfit,
    };
    let mut wanted: Vec<(&str, &[String], Want<'_>, Option<(&HostRead, Value)>)> = Vec::new();
    for field in compared.unwrap_or_default() {
        let path = field.path.as_slice();
        match &field.value {
            Compare::Written(value) => wanted.push((field.parameter.as_str(), path, Want::Value(value.clone()), None)),
            Compare::Stated(stated) => wanted.push((field.parameter.as_str(), path, Want::Stated(stated), None)),
            Compare::Answer(read) => {
                let whole = session.answered_now(read.row, &read.empty);
                let value = read_at(read, &whole, key_at(read)).unwrap_or(Value::None);
                let equal = same_as(read, &whole, &value);
                if !equal.is_empty() {
                    let equal_reads: Vec<String> = equal.iter().map(|key| with_key(read, key)).collect();
                    let first = equal_reads.first().cloned().unwrap_or_default();
                    return Some(vec![
                        format!(
                            "`{}` is {}, and so is {}, so this test cannot tell which one a call was handed",
                            read.spelled,
                            shown(&field.parameter, path, &value),
                            listed(&equal_reads)
                        ),
                        format!("make them differ: give one of them a value of its own, as `given {first} = …`"),
                    ]);
                }
                wanted.push((field.parameter.as_str(), path, Want::Value(value), Some((read, whole))));
            }
        }
    }
    let made: Vec<(ExternId, &[Value])> = session
        .calls_made
        .iter()
        .filter(|(seq, made, _)| *seq > from && one_declaration(plan, *made, ext))
        .map(|(_, made, args)| (*made, args.as_slice()))
        .collect();
    let held = match (compared, made.as_slice()) {
        (Some(_), [(row, handed)]) => {
            let carried = carried(plan, *row, handed);
            wanted
                .iter()
                .all(|(cmp, path, w, _)| holds(plan, *row, &carried, cmp, path, w.as_wanted()))
        }
        (Some(_), _) => false,
        (None, made) => made.is_empty(),
    };
    if held {
        return None;
    }
    if made.is_empty() && !session.started() {
        return Some(session.no_experience_lines());
    }
    let name = extern_name(plan, ext);
    let since_text = match since {
        Since::Start => "in this test".to_owned(),
        Since::Line { file, line } => format!("since {file}:{line}"),
    };
    let head = match made.len() {
        0 => format!("no call of `{name}` {since_text}"),
        1 => format!("1 call of `{name}` {since_text}:"),
        count => format!("{count} calls of `{name}` {since_text}:"),
    };
    let mut lines = vec![head];
    for (row, handed) in made {
        let carried = carried(plan, row, handed);
        let mut params: Vec<(String, Shown, bool, Option<String>)> = Vec::new();
        for at in &carried {
            let mut against = wanted.iter().filter(|(cmp, ..)| *cmp == at.name);
            let differs = against
                .clone()
                .any(|(_, path, w, _)| !holds(plan, row, &carried, &at.name, path, w.as_wanted()));
            let is = match against.find(|(_, path, ..)| path.is_empty()) {
                Some((_, _, _, Some((read, whole)))) if differs => {
                    same_as(read, whole, at.value).first().map(|key| with_key(read, key))
                }
                _ => None,
            };
            params.push((at.name.clone(), Shown::of(plan, at.ty, shapes, at.value), differs, is));
        }
        let written = joined_shown(params.iter().map(|(n, v, ..)| (Some(n.as_str()), v)), " = ");
        let said: Vec<String> = params
            .iter()
            .filter(|(_, _, differs, _)| *differs)
            .map(|(n, _, _, is)| match is {
                Some(read) => format!("`{n}` is `{read}`"),
                None => format!("`{n}` differs"),
            })
            .collect();
        let line = if said.is_empty() {
            format!("{name}({written})")
        } else {
            format!("{name}({written}), whose {}", said.join(", "))
        };
        lines.push(line);
    }
    for (parameter, path, value, read) in &wanted {
        if let (Want::Value(value), Some((read, _))) = (value, read) {
            lines.push(format!(
                "`{}` is {}, as the test's host answers it",
                read.spelled,
                shown(parameter, path, value)
            ));
        }
    }
    Some(lines)
}

pub(crate) struct StepFailure {
    pub(crate) span: Option<Span>,
    pub(crate) expected: String,
    pub(crate) found: Vec<String>,
}

pub(crate) struct StepDriver<'a> {
    pub(crate) session: StandaloneSession<'a>,
    pub(crate) times: NextTimes,
    looked: Looked,
    leading_provide_idx: Option<usize>,
    pub(crate) needs_screen: Vec<NeedsScreen>,
}

impl<'a> StepDriver<'a> {
    pub(crate) fn check_step_without_mutating(
        &self,
        test: &CompiledTest,
        step_idx: usize,
    ) -> bool {
        let mut copy = StepDriver {
            session: self.session.clone(),
            times: self.times.clone(),
            looked: self.looked.clone(),
            leading_provide_idx: self.leading_provide_idx,
            needs_screen: Vec::new(),
        };
        copy.run_step(test, step_idx).is_ok()
    }

    pub(crate) fn start(
        plan: &'a Plan,
        names: &'a SceneNames,
        test: &'a CompiledTest,
    ) -> Result<Self, StepFailure> {
        if let TestKind::Call { at, .. } = test.kind {
            return Err(StepFailure {
                span: Some(at),
                expected: "the machine takes the step in".to_owned(),
                found: vec![
                    "server `call` tests require Nuxie Cloud (not supported in standalone `nux`)"
                        .to_owned(),
                ],
            });
        }

        if !test.unnamed {
            return Err(StepFailure {
                span: test.steps.first().map(|s| s.span),
                expected: "the machine takes the step in".to_owned(),
                found: vec![
                    "multi-device `on <device>` tests require Nuxie Cloud (not supported in standalone `nux`)"
                        .to_owned(),
                ],
            });
        }

        let Some(mut session) = StandaloneSession::new(plan, names, test) else {
            return Err(StepFailure {
                span: None,
                expected: "the machine takes the step in".to_owned(),
                found: vec![
                    "the plan cannot make an Experience: its state's starting values cannot be worked out"
                        .to_owned(),
                ],
            });
        };

        let leading_provide = test
            .steps
            .iter()
            .enumerate()
            .take_while(|(_, step)| {
                matches!(
                    step.act,
                    Act::Size { .. }
                        | Act::Scheme { .. }
                        | Act::Motion { .. }
                        | Act::TextSize(_)
                        | Act::On(0)
                        | Act::Provide(_)
                )
            })
            .find_map(|(idx, step)| match &step.act {
                Act::Provide(caps) => Some((idx, caps.as_slice())),
                _ => None,
            });
        let initially_open = match leading_provide {
            Some((_, caps)) => {
                let set: std::collections::BTreeSet<String> = caps.iter().cloned().collect();
                let has_ui = set.contains("ui");
                session.provided_capabilities = Some(set);
                if !has_ui {
                    session.device.set_open(false);
                }
                has_ui
            }
            None => true,
        };
        let leading_provide_idx = leading_provide.map(|(idx, _)| idx);

        let times = NextTimes::at_start(test);
        let mut initial_items = vec![
            KnownItem::Fact {
                fact: KnownFact::Here,
                value: Value::Bool(initially_open),
                changed: Moment(0),
                became_true: initially_open.then_some(Moment(0)),
            },
            KnownItem::Fact {
                fact: KnownFact::Clear,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            },
        ];
        initial_items.extend(times.initial_items());
        for answered in &test.answers {
            if session.apply_device_answer(answered.row, &answered.value) {
                continue;
            }
            if let Some(item) = known_item_for(answered.row, &answered.value, Moment(0)) {
                initial_items.push(item);
            }
        }
        if let Err(found) = session.update_device_resource_with_rest(false) {
            return Err(StepFailure {
                span: None,
                expected: expected_text(plan, None),
                found,
            });
        }
        if let Err(found) = session.learn_items(initial_items, true) {
            return Err(StepFailure {
                span: None,
                expected: expected_text(plan, None),
                found,
            });
        }
        if let Some(found) = session
            .last_step_declined
            .take()
            .or_else(|| {
                session
                    .ended()
                    .filter(|e| matches!(e, Ending::Fault(_)))
                    .map(|e| vec![describe_ending(&e)])
            })
        {
            return Err(StepFailure {
                span: None,
                expected: "the machine takes the step in".to_owned(),
                found,
            });
        }

        Ok(Self {
            session,
            times,
            looked: Looked::default(),
            leading_provide_idx,
            needs_screen: Vec::new(),
        })
    }

    pub(crate) fn run_step(
        &mut self,
        test: &CompiledTest,
        step_idx: usize,
    ) -> Result<(), StepFailure> {
        let Some(written) = test.steps.get(step_idx) else {
            return Ok(());
        };
        let Self {
            session,
            times,
            looked,
            leading_provide_idx,
            needs_screen,
        } = self;
        let plan = session.plan;
        if Some(step_idx) == *leading_provide_idx {
            return Ok(());
        }
        let span = written.span;
        let act = &written.act;
        if let Some(screen_step) = needs_screen_step(session, act) {
            needs_screen.push(NeedsScreen {
                step: screen_step,
                line: span.start.line,
            });
            return Ok(());
        }
        if matches!(act, Act::Wait(_)) {
            return Ok(());
        }
        if let Some(StepTiming { from: Some(_), .. }) = written.timing {
            needs_screen.push(NeedsScreen {
                step: "from=",
                line: span.start.line,
            });
        }

        // Server-only steps fail cleanly in standalone mode.
        let server_only_reason: Option<&str> = match act {
            Act::On(device) if *device > 0 => {
                Some("multi-device `on <device>` tests require Nuxie Cloud (not supported in standalone `nux`)")
            }
            Act::Event { side: Place::Server, .. } => {
                Some("server events (`event server`) require Nuxie Cloud (not supported in standalone `nux`)")
            }
            Act::ExpectHeld(Place::Server) => {
                Some("server handoff (`expect held server`) requires Nuxie Cloud (not supported in standalone `nux`)")
            }
            Act::ExpectSaved { .. } | Act::ExpectSavedIs { .. } => {
                Some("server persistence (`expect saved`) requires Nuxie Cloud (not supported in standalone `nux`)")
            }
            _ => None,
        };
        if let Some(reason) = server_only_reason {
            return Err(StepFailure {
                span: Some(span),
                expected: expected_text(plan, Some(act)),
                found: vec![reason.to_owned()],
            });
        }

        // Element pre-checks.
        if let Some(element) = element_of(act) {
            let found = session.there(element);
            let elem_err = match (act, found) {
                (Act::ExpectMissing(_), Err(_))
                | (
                    Act::ExpectHas(_)
                    | Act::Tap(_)
                    | Act::TapTwice(_)
                    | Act::Press(_)
                    | Act::Focus(_)
                    | Act::Blur(_)
                    | Act::ExpectFocused(Some(_))
                    | Act::SwipeElement { .. }
                    | Act::ScrollTo { .. }
                    | Act::Type { .. }
                    | Act::Slide { .. }
                    | Act::Select { .. },
                    Ok(_),
                ) => None,
                (Act::ExpectMissing(_), Ok(_)) => Some(vec![format!("`{}` is there", element.id)]),
                (Act::ExpectText { words, .. }, Ok((on, instance))) => {
                    let (said, joined) = session.text_of(instance, on);
                    if said == *words {
                        None
                    } else if joined.len() > 1 {
                        let lines_list = joined
                            .iter()
                            .map(|(file, line)| format!("{file}:{line}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        Some(vec![
                            format!("`{}` says {}", element.id, Shown::Text(said)),
                            format!("joined, with a space, from the `text` lines at {lines_list}"),
                            "give one of them an `id` of its own to check it alone".to_owned(),
                        ])
                    } else {
                        Some(vec![format!("`{}` says {}", element.id, Shown::Text(said))])
                    }
                }
                (_, Err(err)) => Some(err),
                (_, Ok(_)) => None,
            };
            if let Some(err) = elem_err {
                return Err(StepFailure {
                    span: Some(span),
                    expected: expected_text(plan, Some(act)),
                    found: err,
                });
            }
            if matches!(
                act,
                Act::ExpectHas(_) | Act::ExpectMissing(_) | Act::ExpectText { .. }
            ) {
                return Ok(());
            }
        }

        // Send/call/haptic expectations.
        if matches!(
            act,
            Act::ExpectSent { .. }
                | Act::ExpectNotSent { .. }
                | Act::ExpectCalled { .. }
                | Act::ExpectNotCalled { .. }
                | Act::ExpectHaptic { .. }
                | Act::ExpectNotHaptic { .. }
        ) {
            let at = Since::Line {
                file: test.file.clone(),
                line: span.start.line,
            };
            let err = match act {
                Act::ExpectSent { send, fields, shapes } => {
                    check_sent(session, looked, *send, Some(fields.as_slice()), shapes, at)
                }
                Act::ExpectNotSent { send, shapes } => {
                    check_sent(session, looked, *send, None, shapes, at)
                }
                Act::ExpectCalled { ext, fields, shapes } => {
                    check_called(session, looked, *ext, Some(fields.as_slice()), shapes, at)
                }
                Act::ExpectNotCalled { ext, shapes } => {
                    check_called(session, looked, *ext, None, shapes, at)
                }
                Act::ExpectHaptic { preset, intensity } => {
                    check_haptic(
                        session,
                        looked,
                        Some(preset.as_str()),
                        intensity.map(f64::from),
                        true,
                        at,
                    )
                }
                Act::ExpectNotHaptic { preset } => {
                    check_haptic(session, looked, preset.as_deref(), None, false, at)
                }
                _ => None,
            };
            if let Some(err) = err {
                return Err(StepFailure {
                    span: Some(span),
                    expected: expected_text(plan, Some(act)),
                    found: err,
                });
            }
            return Ok(());
        }

        // Compile-time constant expectations.
        if let Act::ExpectConstant {
            name,
            path,
            equal,
            found: actual,
            expected: want,
            ty,
            shapes,
        } = act
        {
            let matches = if *equal { actual == want } else { actual != want };
            if !matches {
                let mut written = name.clone();
                for part in path {
                    match part {
                        ReadPart::Field { name, .. } => written.push_str(&format!(".{name}")),
                        ReadPart::Key { name, .. } => written.push_str(&format!("[{name}]")),
                        ReadPart::Item(at) => written.push_str(&format!("[{at}]")),
                    }
                }
                return Err(StepFailure {
                    span: Some(span),
                    expected: expected_text(plan, Some(act)),
                    found: vec![format!("`{written}` is {}", Shown::of(plan, *ty, shapes, actual))],
                });
            }
            return Ok(());
        }
        if let Act::ExpectConstantRead { name, is, not } = act {
            let actual = matches!(is, ReadIs::Current);
            let want = !*not;
            if actual != want {
                return Err(StepFailure {
                    span: Some(span),
                    expected: expected_text(plan, Some(act)),
                    found: vec![format!(
                        "`pending({name})` is false, `failed({name})` is false and `current({name})` is true"
                    )],
                });
            }
            return Ok(());
        }

        // Execute step.
        session.last_step_declined = None;
        let step_result: Result<(), Vec<String>> = match act {
            Act::Given { row, value } => {
                if session.apply_device_answer(*row, value) {
                    session.update_device_resource()
                } else if let Some(item) = known_item_for(*row, value, session.clock) {
                    session.learn_items(vec![item], true)
                } else {
                    Ok(())
                }
            }
            Act::ClockTo(at) => session.move_clock(times, Moment(*at)),
            Act::ClockBy(delta) => session.clock_by(times, *delta),
            Act::Event { name, fields, .. } => session.trigger_event(name, fields.clone()),
            Act::Tap(element) | Act::Press(element) => match session.there(element) {
                Ok((on, instance)) => {
                    let path = path_of(on);
                    let comp = on.view;
                    let obj = on.object;
                    session.tapped(instance, comp, path, obj, &element.id, TAP, Vec::new())
                }
                Err(err) => Err(err),
            },
            Act::Focus(element) => match session.there(element) {
                Ok((on, instance)) => {
                    let path = path_of(on);
                    if session.control_is_disabled(instance, &path, on.view, on.object) {
                        Err(vec![format!("`{}` is disabled and cannot take focus", element.id)])
                    } else {
                        let next = (instance, path, on.view, on.object);
                        if session.focused.as_ref() != Some(&next) {
                            let prev = session.focused.take();
                            session.focused = Some(next);
                            if let Some((pi, pp, pc, po)) = prev {
                                session
                                    .fire_object_handler(pi, pp, pc, po, primer_plan::BLUR_EVENT, Vec::new())
                                    .map(|_| ())
                            } else {
                                Ok(())
                            }
                        } else {
                            Ok(())
                        }
                    }
                }
                Err(err) => Err(err),
            },
            Act::Blur(element) => match session.there(element) {
                Ok((on, instance)) => {
                    let path = path_of(on);
                    let target = (instance, path.clone(), on.view, on.object);
                    if session.focused.as_ref() != Some(&target) {
                        let actual = session
                            .focused
                            .as_ref()
                            .and_then(|(_, _, c, o)| session.names.name(*c, *o))
                            .unwrap_or("none");
                        Err(vec![format!("`{}` is not focused (focused control is `{actual}`)", element.id)])
                    } else {
                        session.focused = None;
                        session
                            .fire_object_handler(instance, path, on.view, on.object, primer_plan::BLUR_EVENT, Vec::new())
                            .map(|_| ())
                    }
                }
                Err(err) => Err(err),
            },
            Act::PressKey(key) => session.press_key(key),
            Act::ExpectFocused(None) => {
                if let Some((_, _, fc, fo)) = &session.focused {
                    let actual = session.names.name(*fc, *fo).unwrap_or("?");
                    Err(vec![format!("`{actual}` is focused, expected none")])
                } else {
                    Ok(())
                }
            }
            Act::ExpectFocused(Some(element)) => match session.there(element) {
                Ok((on, instance)) => {
                    let expected = (instance, path_of(on), on.view, on.object);
                    if session.focused.as_ref() == Some(&expected) {
                        Ok(())
                    } else {
                        let actual = session
                            .focused
                            .as_ref()
                            .and_then(|(_, _, fc, fo)| session.names.name(*fc, *fo))
                            .map(|n| format!("`{n}`"))
                            .unwrap_or_else(|| "none".to_owned());
                        Err(vec![format!("focused control is {actual}, expected `{}`", element.id)])
                    }
                }
                Err(err) => Err(err),
            },
            Act::TapTwice(element) => {
                let first = match session.there(element) {
                    Ok((on, instance)) => {
                        let path = path_of(on);
                        session
                            .tapped(instance, on.view, path, on.object, &element.id, TAP, Vec::new())
                            .and_then(|()| session.tell_settings())
                    }
                    Err(err) => Err(err),
                };
                if let Err(err) = first {
                    Err(err)
                } else if let Some(declined) = session
                    .last_step_declined
                    .take()
                    .or_else(|| session.ended().filter(|e| matches!(e, Ending::Fault(_))).map(|e| vec![describe_ending(&e)]))
                {
                    return Err(StepFailure {
                        span: Some(span),
                        expected: "the machine takes the step in".to_owned(),
                        found: declined,
                    });
                } else {
                    match session.there(element) {
                        Ok((on, instance)) => {
                            let path = path_of(on);
                            session.tapped(instance, on.view, path, on.object, &element.id, TAP, Vec::new())
                        }
                        Err(err) => Err(err),
                    }
                }
            }
            Act::SwipeElement { element, direction, .. } => {
                let event = match direction {
                    SwipeDirection::Right => "swiperight",
                    SwipeDirection::Left => "swipeleft",
                    SwipeDirection::Up => "swipeup",
                    SwipeDirection::Down => "swipedown",
                };
                match session.there(element) {
                    Ok((on, instance)) => {
                        let path = path_of(on);
                        let t = session.plan.tables();
                        let has_swipe_handler = t.handlers.iter().any(|h| {
                            h.component == on.view
                                && h.object == on.object
                                && t.string(h.event) == Some(event)
                        });
                        if !has_swipe_handler
                            && scroll_snap_info(session.plan, on.view, on.object).is_some()
                        {
                            session.scroll_snap_swipe(instance, path, on.view, on.object, *direction)
                        } else {
                            session.tapped(instance, on.view, path, on.object, &element.id, event, Vec::new())
                        }
                    }
                    Err(err) => Err(err),
                }
            }
            Act::ScrollTo { element, target } => match session.there(element) {
                Ok((on, instance)) => {
                    if scroll_snap_info(session.plan, on.view, on.object).is_some() {
                        let path = path_of(on);
                        let idx = if target.is_finite() {
                            target.max(0.0).round() as u32
                        } else {
                            0
                        };
                        session.scroll_snap_to(instance, path, on.view, on.object, idx)
                    } else {
                        Ok(())
                    }
                }
                Err(err) => Err(err),
            },
            Act::Type { element, typed } => session.type_element(element, typed),
            Act::Slide { element, value } => match session.there(element) {
                Ok((on, instance)) => {
                    let path = path_of(on);
                    session.slide_in(instance, path, on.view, on.object, *value)
                }
                Err(err) => Err(err),
            },
            Act::Select { element, value } => session.select_element(element, value),
            Act::Provide(caps) => {
                let set: std::collections::BTreeSet<String> = caps.iter().cloned().collect();
                let has_ui = set.contains("ui");
                session.provided_capabilities = Some(set);
                if has_ui && !session.device.is_open() {
                    session.app_opens(times)
                } else if !has_ui && session.device.is_open() {
                    session.app_closes().and_then(|()| {
                        if !session.device.running() && session.has_eligible_non_ui_rest_task() {
                            session.try_begin_at_rest()
                        } else {
                            Ok(())
                        }
                    })
                } else if session.device.running() {
                    if let Some(event) =
                        session.event_envelope(EventKind::Known { items: Vec::new() })
                    {
                        session.deliver(event).map(|_| ())
                    } else {
                        Ok(())
                    }
                } else {
                    session.try_begin_at_rest()
                }
            }
            Act::AppCloses => session.app_closes(),
            Act::AppOpens => session.app_opens(times),
            Act::Offline => {
                session.online = false;
                session.update_device_resource()
            }
            Act::Online => {
                session.online = true;
                session.update_device_resource()
            }
            Act::On(_) => Ok(()),
            Act::Reply { ext, reply } => session.reply(*ext, reply),
            Act::Fail { ext, code, reason, message } => {
                session.fail_call(*ext, *code, reason, message)
            }
            Act::Swipe => session.swipe(),
            Act::SwipeBack => session.swipe_back(),
            Act::Back => session.back(),
            Act::Navigate { address, refused } => session.navigate(address, *refused),
            Act::Size { .. } | Act::Scheme { .. } | Act::Motion { .. } | Act::TextSize(_) => {
                set_settings(&mut session.settings, act);
                Ok(())
            }
            Act::ExpectRoute(route) => {
                let want = route.map(|r| {
                    plan.tables()
                        .routes
                        .get(r.index())
                        .map_or_else(|| "?".to_owned(), |row| named(plan, row.name))
                });
                check_route(session, want.as_deref())
            }
            Act::ExpectEntry(route) => {
                let want = route.map(|r| {
                    plan.tables()
                        .stack_routes
                        .get(r.index())
                        .map_or_else(|| "?".to_owned(), |row| named(plan, row.name))
                });
                check_route(session, want.as_deref())
            }
            Act::ExpectStatusBar(want) => check_status_bar(session, *want),
            Act::ExpectHomeBar(want) => check_home_bar(session, *want),
            Act::ExpectOwed(action) => {
                let want = plan
                    .tables()
                    .actions
                    .get(action.index())
                    .map_or_else(|| "?".to_owned(), |row| named(plan, row.name));
                if !session.started() {
                    Err(session.no_experience_lines())
                } else if let Some(ending) = session.ended() {
                    Err(vec![describe_ending(&ending)])
                } else {
                    let owed = session.owed_names();
                    if owed.iter().any(|name| name == &want) {
                        Ok(())
                    } else {
                        let mut lines = vec![if owed.is_empty() {
                            "the Experience owes nothing".to_owned()
                        } else {
                            format!("the Experience owes {}", listed(&owed))
                        }];
                        if !session.device.is_open() {
                            lines.push("an Experience is open on the person's device and the app is closed, so nothing runs until `app opens`".to_owned());
                            lines.push("write `app opens` first, then expect what the person sees".to_owned());
                        }
                        Err(lines)
                    }
                }
            }
            Act::ExpectHeld(Place::Client) => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else if let Some(ending) = session.ended() {
                    Err(vec![describe_ending(&ending)])
                } else {
                    Ok(())
                }
            }
            Act::ExpectEnded => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else if session.ended().is_some() {
                    Ok(())
                } else {
                    let mut lines = session.open_lines();
                    for (read, source, val) in session.still_asked() {
                        let v = val.map_or_else(|| "…".to_owned(), |s| s.to_string());
                        lines.push(format!(
                            "`{read}` is still asked of `{source}`, and an Experience that is still asking does not end"
                        ));
                        lines.push(format!(
                            "write `given {read} = {v}` before the first step, or `{source} answers {v}` as a step"
                        ));
                    }
                    Err(lines)
                }
            }
            Act::ExpectState {
                read,
                equal,
                value,
                ty,
                shapes,
                empty,
            } => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else {
                    let whole = spelled_state(read, read.path.len());
                    match session.reach(read, empty.as_ref()) {
                        ReachResult::Value(actual) => {
                            let ok = if *equal { actual == *value } else { actual != *value };
                            if ok {
                                Ok(())
                            } else {
                                Err(vec![format!(
                                    "`{whole}` is {}",
                                    Shown::of(plan, *ty, shapes, &actual)
                                )])
                            }
                        }
                        ReachResult::NoneAt(at) => Err(vec![format!(
                            "`{}` is none, so there is no `{whole}`",
                            spelled_state(read, at)
                        )]),
                        ReachResult::PastEnd { at, items } => {
                            let held = if items == 1 {
                                "1 item".to_owned()
                            } else {
                                format!("{items} items")
                            };
                            Err(vec![format!(
                                "`{}` holds {held}, so there is no `{whole}`",
                                spelled_state(read, at)
                            )])
                        }
                        ReachResult::Gone => match session.ended() {
                            Some(ending) => Err(vec![describe_ending(&ending)]),
                            None => Err(session.open_lines()),
                        },
                    }
                }
            }
            Act::ExpectStateIs {
                read,
                variant,
                ty,
                shapes,
                empty,
            } => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else {
                    let whole = spelled_state(read, read.path.len());
                    match session.reach(read, empty.as_ref()) {
                        ReachResult::Value(actual) => {
                            let ok = matches!(
                                &actual,
                                Value::Record(items) if matches!(items.first(), Some(Value::Text(tag)) if tag == variant)
                            );
                            if ok {
                                Ok(())
                            } else {
                                Err(vec![format!(
                                    "`{whole}` is {}",
                                    Shown::of(plan, *ty, shapes, &actual)
                                )])
                            }
                        }
                        ReachResult::NoneAt(at) => Err(vec![format!(
                            "`{}` is none, so there is no `{whole}`",
                            spelled_state(read, at)
                        )]),
                        ReachResult::PastEnd { at, items } => {
                            let held = if items == 1 {
                                "1 item".to_owned()
                            } else {
                                format!("{items} items")
                            };
                            Err(vec![format!(
                                "`{}` holds {held}, so there is no `{whole}`",
                                spelled_state(read, at)
                            )])
                        }
                        ReachResult::Gone => match session.ended() {
                            Some(ending) => Err(vec![describe_ending(&ending)]),
                            None => Err(session.open_lines()),
                        },
                    }
                }
            }
            Act::ExpectAsked { mutation, name, failed, not } => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else if let Some(held) = session
                    .record()
                    .and_then(|r| r.mutations().get(mutation.index()))
                {
                    let pending = !held.out.is_empty() || !held.waiting.is_empty();
                    let is_failed = held.failure.is_some();
                    let actual = if *failed { is_failed } else { pending };
                    if actual == !*not {
                        Ok(())
                    } else {
                        Err(vec![format!(
                            "`pending({name})` is {pending} and `failed({name})` is {is_failed}"
                        )])
                    }
                } else {
                    Err(session.no_experience_lines())
                }
            }
            Act::ExpectRead { read, name, is, not } => {
                if !session.started() {
                    Err(session.no_experience_lines())
                } else if let Some(record) = session.record() {
                    let status = record.state().read_status(*read).unwrap_or_default();
                    let actual = match is {
                        ReadIs::Pending => status.pending,
                        ReadIs::Failed => status.failed,
                        ReadIs::Current => status.current,
                    };
                    if actual == !*not {
                        Ok(())
                    } else {
                        Err(vec![format!(
                            "`pending({name})` is {}, `failed({name})` is {} and `current({name})` is {}",
                            status.pending, status.failed, status.current
                        )])
                    }
                } else {
                    Err(session.no_experience_lines())
                }
            }
            Act::Wait(_)
            | Act::Flick { .. }
            | Act::Scroll { .. }
            | Act::Drag { .. }
            | Act::PullSheet { .. }
            | Act::ExpectText { .. }
            | Act::ExpectHas(_)
            | Act::ExpectMissing(_)
            | Act::ExpectSent { .. }
            | Act::ExpectNotSent { .. }
            | Act::ExpectCalled { .. }
            | Act::ExpectNotCalled { .. }
            | Act::ExpectHaptic { .. }
            | Act::ExpectNotHaptic { .. }
            | Act::ExpectConstant { .. }
            | Act::ExpectConstantRead { .. }
            | Act::ExpectHeld(Place::Server)
            | Act::ExpectSaved { .. }
            | Act::ExpectSavedIs { .. } => Ok(()),
        };

        let step_result = step_result.and_then(|()| session.tell_settings());
        if let Err(found) = step_result {
            return Err(StepFailure {
                span: Some(span),
                expected: expected_text(plan, Some(act)),
                found,
            });
        }
        if let Some(declined) = session
            .last_step_declined
            .take()
            .or_else(|| session.ended().filter(|e| matches!(e, Ending::Fault(_))).map(|e| vec![describe_ending(&e)]))
        {
            return Err(StepFailure {
                span: Some(span),
                expected: "the machine takes the step in".to_owned(),
                found: declined,
            });
        }
        Ok(())
    }
}

pub(crate) fn run_one(
    label: &str,
    files: &[(&str, &str)],
    plan: &Plan,
    names: &SceneNames,
    test: &CompiledTest,
    collect_properties: bool,
) -> Tested {
    let kind = match test.kind {
        TestKind::Component => "component",
        TestKind::Take => "take",
        TestKind::Call { .. } => "call",
    };
    let text = files
        .iter()
        .find(|(path, _)| *path == test.file)
        .map_or("", |(_, text)| *text);
    let test_label = if test.kind == TestKind::Take {
        format!("take {}", test.name)
    } else {
        test.name.clone()
    };
    let make_failure = |failure: StepFailure| TestFailure {
        experience: label.to_owned(),
        test: test_label.clone(),
        at: Written::at(&test.file, text, failure.span.unwrap_or(test.span)),
        expected: failure.expected,
        found: failure.found,
        on: None,
    };

    let mut driver = match StepDriver::start(plan, names, test) {
        Ok(driver) => driver,
        Err(failure) => {
            return Tested {
                name: test.name.clone(),
                kind,
                file: test.file.clone(),
                failure: Some(make_failure(failure)),
                needs_screen: Vec::new(),
                properties: Vec::new(),
            };
        }
    };

    for step_idx in 0..test.steps.len() {
        if let Err(failure) = driver.run_step(test, step_idx) {
            return Tested {
                name: test.name.clone(),
                kind,
                file: test.file.clone(),
                failure: Some(make_failure(failure)),
                needs_screen: driver.needs_screen,
                properties: Vec::new(),
            };
        }
    }

    let properties = if collect_properties && matches!(test.kind, TestKind::Component | TestKind::Take) {
        driver.session.live_top_properties()
    } else {
        Vec::new()
    };
    Tested {
        name: test.name.clone(),
        kind,
        file: test.file.clone(),
        failure: None,
        needs_screen: driver.needs_screen,
        properties,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use primer_compile::Header;
    use primer_folder::{Compiled, Folder, compile};

    use crate::test_folder;

    fn run_tests(files: &[(&str, &str)]) -> Vec<primer_folder::Tested> {
        let header = Header {
            app: "app",
            experience: "haptics-test",
            version: 1,
        };
        let built = match compile(&Folder {
            root: "main",
            header,
            files,
            assets: &[],
            drawings: &[],
        }) {
            Compiled::Built(b) => b,
            Compiled::Refused(r) => panic!("compile refused:\n{}", r.text(files)),
        };
        test_folder(&built, files, "haptics-test")
    }

    #[test]
    fn expect_haptic_and_device_supports_haptics_and_offline_online_parity() {
        let main_pr = r#"
use device from "nux/app"

routes nav
  home "/"

event client opened()

component App
  state supported = false
  on opened
    start
  action start
    supported = device.supportsHaptics
    if device.supportsHaptics
      haptic "selection"
    nav = push(nav, path("home"))
  action confirm
    haptic "light"
    haptic "success" intensity=0.75
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(confirm=confirm, close=close)

component Home
  props
    confirm: action
    close: action
  action local_bump
    haptic "rigid" intensity=0.4
  view
    column
      button id="confirm_btn" press=confirm
        text "Confirm"
      button id="local_btn" press=local_bump
        text "Bump"
      button id="close_btn" press=close
        text "Close"
"#;
        let test_pr = r#"
test "device supports haptics true and root + child + offline/online parity"
  given device.supportsHaptics = true
  event opened
  expect haptic "selection"
  expect state supported == true
  expect not haptic
  tap "confirm_btn"
  expect haptic "light"
  expect haptic "success" intensity=0.75005
  expect not haptic
  offline
  tap "local_btn"
  expect haptic "rigid" intensity=0.4
  expect not haptic "error"
  online
  tap "close_btn"
  expect ended

test "device supports haptics false skips startup haptic"
  given device.supportsHaptics = false
  event opened
  expect state supported == false
  expect not haptic

test "intensity mismatch fails cleanly"
  given device.supportsHaptics = true
  event opened
  expect haptic "selection"
  tap "confirm_btn"
  expect haptic "success" intensity=0.5
"#;
        let results = run_tests(&[("main.pr", main_pr), ("main.test.pr", test_pr)]);
        assert_eq!(results.len(), 3);
        assert!(results[0].failure.is_none(), "test 0 failed: {:?}", results[0].failure);
        assert!(results[1].failure.is_none(), "test 1 failed: {:?}", results[1].failure);
        assert!(
            results[2].failure.is_some(),
            "test 2 expected intensity mismatch failure"
        );
    }

    #[test]
    fn haptic_only_starting_action_starts_emits_and_finishes() {
        let main_pr = r#"
event client ping()

component App
  on ping
    buzz_once
  action buzz_once
    haptic "selection"
"#;
        let test_pr = r#"
test "haptic-only starting action finishes cleanly"
  event ping
  expect haptic "selection"
  expect ended
"#;
        let results = run_tests(&[("main.pr", main_pr), ("main.test.pr", test_pr)]);
        assert_eq!(results.len(), 1);
        assert!(results[0].failure.is_none(), "haptic-only test failed: {:?}", results[0].failure);
    }

    #[test]
    fn expect_status_bar_and_home_bar_covers_static_auto_reactive_sheet_and_failures() {
        let main_pr = r##"
routes nav
  intro "/"
  dark_auto "/dark"
  sheet_view "/sheet"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("intro"))

  action to_dark
    nav = push(nav, path("dark_auto"))

  action to_sheet
    nav = push(nav, path("sheet_view"))

  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Intro(next=to_dark)  presentation="cover"
      if e.name == "dark_auto"
        DarkAuto(open_sheet=to_sheet)  presentation="push"
      if e.name == "sheet_view"
        SheetView  presentation="sheet" swipe=none

component Intro
  props
    next: action
  state ready = false
  action reveal
    ready = true
  view
    column id="page" status-bar=(ready ? "light-content" : "hidden") home-bar=(ready ? "dark-content" : "auto-hide") background-color="#101820"
      button id="reveal" press=reveal
        text "Reveal"
      button id="next" press=next
        text "Next"

component DarkAuto
  props
    open_sheet: action
  view
    column id="page" background-color="light-dark(#ffffff, #101820)"
      button id="sheet" press=open_sheet
        text "Open sheet"

component SheetView
  view
    column id="page" status-bar="hidden" home-bar="auto-hide" background-color="#ffffff"
      text "Sheet"
"##;
        let test_pr = r#"
test "reactive status-bar, auto contrast, and sheet rules"
  event opened
  expect status-bar "hidden"
  expect home-bar "auto-hide"
  tap "reveal"
  expect status-bar "light-content"
  expect home-bar "dark-content"
  tap "next"
  expect status-bar "dark-content"
  expect home-bar "dark-content"
  prefer prefers-color-scheme dark
  expect status-bar "light-content"
  expect home-bar "light-content"
  tap "sheet"
  expect status-bar "light-content"
  expect home-bar "auto-hide"

test "mismatch reports resolved bar value"
  event opened
  expect status-bar "dark-content"
"#;
        let results = run_tests(&[("main.pr", main_pr), ("main.test.pr", test_pr)]);
        assert_eq!(results.len(), 2);
        assert!(results[0].failure.is_none(), "system-bars test failed: {:?}", results[0].failure);
        let failure = results[1].failure.as_ref().expect("mismatch test should fail");
        assert!(
            failure.found.iter().any(|line| line.contains("hidden")),
            "expected actual resolved status-bar in failure: {:?}",
            failure
        );
    }
}

fn check_top_system_bars(session: &StandaloneSession<'_>) -> Result<primer_plan::ResolvedSystemBars, Vec<String>> {
    if !session.started() {
        return Err(session.no_experience_lines());
    }
    if let Some(ending) = session.ended() {
        return Err(vec![describe_ending(&ending)]);
    }
    let Some(stack) = session.record().map(|r| r.stack()) else {
        return Err(session.open_lines());
    };
    let Some(top_index) = stack.len().checked_sub(1) else {
        return Err(session.open_lines());
    };
    nux_machine::page::system_bars(session.plan.tables(), &stack, session.view(), top_index)
        .ok_or_else(|| session.open_lines())
}

fn check_status_bar(
    session: &StandaloneSession<'_>,
    want: primer_plan::ResolvedStatusBar,
) -> Result<(), Vec<String>> {
    let bars = check_top_system_bars(session)?;
    let got = bars.status();
    if got == want {
        Ok(())
    } else {
        Err(vec![format!("status-bar is {:?}", got.as_str())])
    }
}

fn check_home_bar(
    session: &StandaloneSession<'_>,
    want: primer_plan::ResolvedHomeBar,
) -> Result<(), Vec<String>> {
    let bars = check_top_system_bars(session)?;
    let got = bars.home();
    if got == want {
        Ok(())
    } else {
        Err(vec![format!("home-bar is {:?}", got.as_str())])
    }
}

fn check_route(session: &StandaloneSession<'_>, want: Option<&str>) -> Result<(), Vec<String>> {
    if want.is_none() {
        if session.ended().is_some() || session.top_route().is_none() {
            return Ok(());
        }
        return Err(session.open_lines());
    }
    if !session.started() {
        return Err(session.no_experience_lines());
    }
    if let Some(ending) = session.ended() {
        return Err(vec![describe_ending(&ending)]);
    }
    if session.top_route().as_deref() == want {
        Ok(())
    } else {
        Err(session.open_lines())
    }
}
