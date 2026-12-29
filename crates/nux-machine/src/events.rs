//! Which told send is an event of hers, and what event: the one place a
//! library send's name meets the event path, the same on her phone and on
//! the server.
//!
//! **Which send.** Three sends of `nuxie/person` are events:
//! `track(name, props?)`, which is what she did by the name the send
//! carries with its `props` as the event's properties ([`tracked_event`]);
//! `update_customer(attributes)`, which writes each field of its shape on
//! her as Nuxie's `$customer_updated` event with them under `$set`
//! ([`customer_update`], [`customer_written`]); and `unset_customer(names)`,
//! which removes each named property on her as Nuxie's `$customer_updated`
//! event with them under `$unset`, or sends nothing when the list is empty
//! ([`customer_unset`], [`customer_unset_names`]). Every other send is none:
//! `nuxie/goals`' `goal`, `nuxie/experiments`' `exposed`, `nuxie/responses`'
//! `submit`, an app's own send, and a send of a library or the app that
//! happens to share either name. A send is matched by the library that
//! declares it and its name, never by the name alone, by the rule the tally
//! counts a `track` by ([`crate::tracked_name`]).
//!
//! **A name Nuxie keeps.** Nuxie's own events are named with a leading
//! `$`, so a `track` under such a name would pass for one of them: it is
//! not an event ([`reserved`]) and the tally does not count it
//! ([`crate::tracked_name`]).
//!
//! **Which host makes it** is not this module's: a host asks it of a send
//! it has decided is its own to make (a phone, a send it told with no task
//! behind it; the server, the rest).
//!
//! **One shape for both hosts.** The properties are plain values by field
//! name ([`Prop`]), and [`props_json`] writes them as the JSON object
//! every host sends, with a moment as the text [`moment_text`] writes. The
//! text is written here by hand, since the machine takes no JSON library;
//! it is the compact form a JSON writer gives (`serde_json`'s): no spaces,
//! fields in the order of their names, and a number as the shortest digits
//! that read back as it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use primer_plan::{AnsweredBy, ExternId, Number, Plan, ReadId, RowId, Tables, TypeId, TypeKind, Value};

use crate::record::Sent;
use crate::state::constant_arguments;
use crate::tally::{PERSON, tracked_name};

/// The library whose `assigned` and `exposed` declare and count experiments.
pub const EXPERIMENTS: &str = "nuxie/experiments";
/// The source of [`EXPERIMENTS`] that reads a person's assigned version.
pub const ASSIGNED: &str = "assigned";
/// The send of [`EXPERIMENTS`] that counts an exposure.
pub const EXPOSED: &str = "exposed";
/// The parameter of [`EXPOSED`] that names the experiment.
const EXPOSED_NAME_PARAM: &str = "name";
/// The variant id given to a Nux holdout variant in the experiments table
/// and in `$experiment_exposure`.
pub const HOLDOUT_VARIANT_ID: &str = "$holdout";

/// One variant of an experiment read from a compiled plan ([`plan_experiments`]).
#[derive(Clone, Debug, PartialEq)]
pub struct PlanExperimentVariant {
    pub id: String,
    pub percentage: f64,
    pub is_holdout: bool,
}

/// An experiment declared by a `nuxie/experiments` `assigned(...)` read in a
/// compiled plan, with its variants and percentages totaling 100.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanExperiment {
    pub name: String,
    pub variants: Vec<PlanExperimentVariant>,
}

/// The parameter of `track` that holds its properties. A call with none
/// has a row without it.
const PROPS: &str = "props";

/// The largest whole number a JSON number holds exactly, 2^53.
const EXACT_WHOLE: f64 = 9_007_199_254_740_992.0;

/// What she tracked: the event's name, exactly as the send gives it, and
/// its properties by field name, none when the call gave no `props`.
#[derive(Clone, Debug, PartialEq)]
pub struct Tracked {
    pub name: String,
    pub props: BTreeMap<String, Prop>,
}

/// One value of a tracked event's properties, by what it is:
///
/// - text, a number and a yes or no as themselves;
/// - an enum value as the text of its case, the word the author wrote;
/// - a duration as a number of whole milliseconds;
/// - a moment as its own case, whole milliseconds since the epoch
///   ([`moment_text`] writes it);
/// - a shape as its fields by name, and a map keyed by an enum as one field
///   for each case, by the case's name;
/// - a list as its items, in order;
/// - an empty optional as [`Prop::None`], and a present one as what it
///   holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Text(String),
    Number(Number),
    Bool(bool),
    /// Whole milliseconds since the Unix epoch.
    Moment(i64),
    /// An empty optional.
    None,
    List(Vec<Prop>),
    Fields(BTreeMap<String, Prop>),
}

/// The event the told send `sent`, made on the plan `t`, is: what she
/// tracked when it is a send of `nuxie/person`'s `track` whose name is
/// text that Nuxie does not keep for itself ([`reserved`]) and whose
/// `props`, when it has them, read as their declared type. None for every
/// other send, and for a `track` whose arguments do not read so (a plan
/// the machine ran never makes one).
pub fn tracked_event(t: &Tables, sent: &Sent) -> Option<Tracked> {
    let name = tracked_name(t, sent)?;
    let row = t.externs.get(sent.send.index())?;
    let parameters = t.fields_of(row.params)?;
    let Some(at) = parameters.iter().position(|parameter| t.string(parameter.name) == Some(PROPS)) else {
        return Some(Tracked { name: name.to_owned(), props: BTreeMap::new() });
    };
    let ty = parameters.get(at)?.ty;
    let props = match prop(t, ty, sent.fields.get(at)?)? {
        Prop::Fields(fields) => fields,
        Prop::None => BTreeMap::new(),
        _ => return None,
    };
    Some(Tracked { name: name.to_owned(), props })
}

/// The send of `nuxie/person` that writes the person's own properties, by
/// its name, and its one parameter, a shape the call states whose fields
/// are the properties written (the compiler's `library::UPDATE_CUSTOMER`).
pub const UPDATE_CUSTOMER: &str = "update_customer";
const ATTRIBUTES: &str = "attributes";

/// The event that carries a write of her properties to the event path:
/// Nuxie's own, with the properties written under [`SET`], as an app's
/// own write of a person's properties carries them.
pub const CUSTOMER_UPDATED: &str = "$customer_updated";

/// The key of an event's properties that holds the person's properties it
/// writes, each by its name.
pub const SET: &str = "$set";

/// The send of `nuxie/person` that removes one or more properties of the
/// person's by name (the compiler's `library::UNSET_CUSTOMER`).
pub const UNSET_CUSTOMER: &str = "unset_customer";
const UNSET_NAMES: &str = "names";

/// The key of an event's properties that holds the names of the person's
/// properties it removes.
pub const UNSET: &str = "$unset";

/// The properties the told send `sent`, made on the plan `t`, writes on
/// the person, by name: each field of the shape handed to `nuxie/person`'s
/// `update_customer`, an empty optional as [`Prop::None`]. None for every
/// other send, and for one whose value does not read as its declared type
/// (a plan the machine ran never makes one). The event that carries them is
/// [`customer_update`]. Which host makes it is not this module's.
pub fn customer_written(t: &Tables, sent: &Sent) -> Option<BTreeMap<String, Prop>> {
    let row = t.externs.get(sent.send.index())?;
    let AnsweredBy::Library(by) = row.by else {
        return None;
    };
    if t.string(by) != Some(PERSON) || t.string(row.name) != Some(UPDATE_CUSTOMER) {
        return None;
    }
    let parameters = t.fields_of(row.params)?;
    let at = parameters.iter().position(|parameter| t.string(parameter.name) == Some(ATTRIBUTES))?;
    let ty = parameters.get(at)?.ty;
    if !matches!(t.type_kind(ty), Some(TypeKind::Shape { .. })) {
        return None;
    }
    match prop(t, ty, sent.fields.get(at)?)? {
        Prop::Fields(fields) => Some(fields),
        _ => None,
    }
}

/// The event a write of her properties is ([`customer_written`]):
/// [`CUSTOMER_UPDATED`], with the properties written under [`SET`].
pub fn customer_update(t: &Tables, sent: &Sent) -> Option<Tracked> {
    let written = customer_written(t, sent)?;
    Some(Tracked { name: CUSTOMER_UPDATED.to_owned(), props: BTreeMap::from([(SET.to_owned(), Prop::Fields(written))]) })
}

/// The property names `send` (with `fields`) removes on `t`, in order, when
/// it is `nuxie/person`'s `unset_customer` with a `string[]` `names`
/// parameter and a list of text values.
fn customer_unset_names_from(t: &Tables, send: ExternId, fields: &[Value]) -> Option<Vec<String>> {
    let row = t.externs.get(send.index())?;
    let AnsweredBy::Library(by) = row.by else {
        return None;
    };
    if t.string(by) != Some(PERSON) || t.string(row.name) != Some(UNSET_CUSTOMER) {
        return None;
    }
    let parameters = t.fields_of(row.params)?;
    let at = parameters.iter().position(|parameter| t.string(parameter.name) == Some(UNSET_NAMES))?;
    let ty = parameters.get(at)?.ty;
    let Some(TypeKind::List(inner)) = t.type_kind(ty) else {
        return None;
    };
    if !matches!(t.type_kind(*inner), Some(TypeKind::Text)) {
        return None;
    }
    match fields.get(at)? {
        Value::List(items) => {
            let mut names = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::Text(name) => names.push(name.clone()),
                    _ => return None,
                }
            }
            Some(names)
        }
        _ => None,
    }
}

/// Whether `send` (with `fields`) on `t` is `nuxie/person`'s `unset_customer`
/// with an empty list of names, which sends nothing.
pub(crate) fn is_empty_customer_unset(t: &Tables, send: ExternId, fields: &[Value]) -> bool {
    customer_unset_names_from(t, send, fields).is_some_and(|names| names.is_empty())
}

/// The property names the told send `sent`, made on the plan `t`, removes
/// from the person, in order: the `names` list handed to `nuxie/person`'s
/// `unset_customer` (keeping any repeated names as written). None for every
/// other send, and for one whose parameter or value is not a list of text
/// (a plan the machine ran never makes one). The event that carries them is
/// [`customer_unset`]. Which host makes it is not this module's.
pub fn customer_unset_names(t: &Tables, sent: &Sent) -> Option<Vec<String>> {
    customer_unset_names_from(t, sent.send, &sent.fields)
}

/// The event a removal of properties of hers is ([`customer_unset_names`]):
/// [`CUSTOMER_UPDATED`], with every removed name in order under [`UNSET`].
/// None when the list is empty (an empty list sends no event).
pub fn customer_unset(t: &Tables, sent: &Sent) -> Option<Tracked> {
    let names = customer_unset_names(t, sent)?;
    if names.is_empty() {
        return None;
    }
    Some(Tracked {
        name: CUSTOMER_UPDATED.to_owned(),
        props: BTreeMap::from([(UNSET.to_owned(), Prop::List(names.into_iter().map(Prop::Text).collect()))]),
    })
}

/// Whether `name` is one Nuxie keeps for its own events: it starts with
/// `$` (the repository's internal event convention). A `track` under such
/// a name is no event of hers ([`tracked_event`]).
pub fn reserved(name: &str) -> bool {
    name.starts_with('$')
}

/// The experiment name of a told send of `nuxie/experiments`'s `exposed(name)`,
/// matched by library and send name. None for every other send.
pub fn exposed_name<'t>(t: &'t Tables, sent: &'t Sent) -> Option<&'t str> {
    exposed_experiment(t, sent.send, &sent.fields)
}

/// The experiment name of `send` with `fields` when it is `nuxie/experiments`'s
/// `exposed(name)`.
pub(crate) fn exposed_experiment<'t>(t: &'t Tables, send: primer_plan::ExternId, fields: &'t [Value]) -> Option<&'t str> {
    let row = t.externs.get(send.index())?;
    if !matches!(row.by, AnsweredBy::Library(lib) if t.string(lib) == Some(EXPERIMENTS)) {
        return None;
    }
    if t.string(row.name) != Some(EXPOSED) {
        return None;
    }
    let parameters = t.fields_of(row.params)?;
    let at = parameters
        .iter()
        .position(|parameter| t.string(parameter.name) == Some(EXPOSED_NAME_PARAM))?;
    match fields.get(at)? {
        Value::Text(name) if !name.trim().is_empty() => Some(name.as_str()),
        _ => None,
    }
}

/// The `nuxie/experiments::assigned(...)` read in `plan` whose constant
/// experiment name equals `experiment`, if any.
pub fn assigned_read_for(plan: &Plan, experiment: &str) -> Option<ReadId> {
    let t = plan.tables();
    for (index, row) in t.reads.iter().enumerate() {
        let Some(ext) = t.externs.get(row.source.index()) else {
            continue;
        };
        if !matches!(ext.by, AnsweredBy::Library(lib) if t.string(lib) == Some(EXPERIMENTS)) {
            continue;
        }
        if t.string(ext.name) != Some(ASSIGNED) {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let read = ReadId(index);
        let Some(arguments) = crate::constant_arguments(plan, read) else {
            continue;
        };
        if matches!(arguments.first(), Some(Value::Text(name)) if name == experiment) {
            return Some(read);
        }
    }
    None
}

/// Every experiment declared by a `nuxie/experiments` `assigned(...)` read
/// in `plan`, in read-row order, with its variants and percentages totaling
/// 100. Every number is a share of everyone: written `split=` shares are used
/// directly and together with `holdout=` total 100; without `split=`, the
/// remaining traffic after `holdout=` is divided evenly across the enum's
/// versions. A holdout variant is placed last with [`HOLDOUT_VARIANT_ID`] and
/// `is_holdout: true`.
pub fn plan_experiments(plan: &Plan) -> Vec<PlanExperiment> {
    let t = plan.tables();
    let mut out = Vec::new();
    for (index, _) in t.reads.iter().enumerate() {
        let Ok(raw) = u32::try_from(index) else { continue };
        let read = ReadId(raw);
        if let Some(experiment) = read_experiment(plan, t, read) {
            out.push(experiment);
        }
    }
    out
}

fn read_experiment(plan: &Plan, t: &Tables, read: ReadId) -> Option<PlanExperiment> {
    let source = t.read_source(read)?;
    if !matches!(source.by, AnsweredBy::Library(lib) if t.string(lib) == Some(EXPERIMENTS)) {
        return None;
    }
    if t.string(source.name) != Some(ASSIGNED) {
        return None;
    }
    let answer_ty = t.read_answer(read)?;
    let enum_ty = match t.type_kind(answer_ty)? {
        TypeKind::Optional(inner) => *inner,
        TypeKind::Enum { .. } => answer_ty,
        _ => return None,
    };
    let cases = t.enum_words(enum_ty)?;
    if cases.len() < 2 || cases.iter().any(|case| case.trim().is_empty() || *case == HOLDOUT_VARIANT_ID) {
        return None;
    }
    let arguments = constant_arguments(plan, read)?;
    let Value::Text(name) = arguments.first()? else {
        return None;
    };
    if name.trim().is_empty() {
        return None;
    }
    let holdout = match arguments.get(2) {
        None | Some(Value::None) => None,
        Some(Value::Some(inner)) => match inner.as_ref() {
            Value::Number(number) => {
                let raw = number.get();
                if !raw.is_finite() || raw.fract() != 0.0 || !(1.0..=99.0).contains(&raw) {
                    return None;
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                Some(raw as u32)
            }
            _ => return None,
        },
        _ => return None,
    };
    let remaining = holdout.map_or(100u32, |h| 100u32.saturating_sub(h));
    let split = match arguments.get(1) {
        None | Some(Value::None) => None,
        Some(Value::Some(inner)) => match inner.as_ref() {
            Value::Text(text) => Some(parse_split(text, cases.len(), remaining)?),
            _ => return None,
        },
        _ => return None,
    };
    let mut variants = Vec::with_capacity(cases.len().saturating_add(usize::from(holdout.is_some())));
    if let Some(shares) = split {
        for (case, share) in cases.iter().zip(shares) {
            variants.push(PlanExperimentVariant {
                id: (*case).to_owned(),
                percentage: f64::from(share),
                is_holdout: false,
            });
        }
    } else {
        let count = u32::try_from(cases.len()).ok()?;
        let remaining_bp = remaining.checked_mul(100)?;
        let base_bp = remaining_bp.checked_div(count)?;
        if base_bp == 0 {
            let share = f64::from(remaining) / f64::from(count);
            for case in &cases {
                variants.push(PlanExperimentVariant {
                    id: (*case).to_owned(),
                    percentage: share,
                    is_holdout: false,
                });
            }
        } else {
            let extra_bp = remaining_bp.checked_rem(count)?;
            for (index, case) in cases.iter().enumerate() {
                let bump = u32::try_from(index).ok().is_some_and(|at| at < extra_bp);
                let share_bp = base_bp.saturating_add(u32::from(bump));
                variants.push(PlanExperimentVariant {
                    id: (*case).to_owned(),
                    percentage: f64::from(share_bp) / 100.0,
                    is_holdout: false,
                });
            }
        }
    }
    if let Some(percent) = holdout {
        variants.push(PlanExperimentVariant {
            id: HOLDOUT_VARIANT_ID.to_owned(),
            percentage: f64::from(percent),
            is_holdout: true,
        });
    }
    Some(PlanExperiment {
        name: name.clone(),
        variants,
    })
}

fn parse_split(text: &str, expected: usize, expected_total: u32) -> Option<Vec<u32>> {
    let mut shares = Vec::with_capacity(expected);
    let mut total = 0u32;
    for token in text.split_ascii_whitespace() {
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let share = token.parse::<u32>().ok()?;
        if share == 0 {
            return None;
        }
        total = total.checked_add(share)?;
        shares.push(share);
    }
    (shares.len() == expected && total == expected_total).then_some(shares)
}

/// `value`, of type `ty`, as a [`Prop`]; none when it is not of that type.
fn prop(t: &Tables, ty: TypeId, value: &Value) -> Option<Prop> {
    Some(match (t.type_kind(ty)?, value) {
        (TypeKind::Optional(_), Value::None) => Prop::None,
        (TypeKind::Optional(inner), Value::Some(held)) => prop(t, *inner, held)?,
        (TypeKind::Number, Value::Number(number)) => Prop::Number(*number),
        (TypeKind::Boolean, Value::Bool(yes)) => Prop::Bool(*yes),
        (TypeKind::Text, Value::Text(text)) => Prop::Text(text.clone()),
        // A duration's milliseconds, as a number: past 2^53 it is the
        // nearest one a number holds.
        #[allow(clippy::cast_precision_loss)]
        (TypeKind::Duration, Value::Duration(millis)) => Prop::Number(Number::new(*millis as f64)?),
        (TypeKind::Moment, Value::Moment(millis)) => Prop::Moment(*millis),
        (TypeKind::Enum { .. }, Value::Text(word)) if t.fits(value, ty) => Prop::Text(word.clone()),
        (TypeKind::Shape { .. }, Value::Record(items)) => {
            let fields = t.fields_of(ty)?;
            if fields.len() != items.len() {
                return None;
            }
            let mut named = BTreeMap::new();
            for (field, item) in fields.iter().zip(items) {
                named.insert(t.string(field.name)?.to_owned(), prop(t, field.ty, item)?);
            }
            Prop::Fields(named)
        }
        (TypeKind::Map { key, value: of }, Value::Record(items)) => {
            let keys = t.map_keys(*key)?;
            if keys.len() != items.len() {
                return None;
            }
            let mut named = BTreeMap::new();
            for (case, item) in keys.into_iter().zip(items) {
                named.insert(case.to_owned(), prop(t, *of, item)?);
            }
            Prop::Fields(named)
        }
        (TypeKind::List(item), Value::List(items)) => Prop::List(items.iter().map(|each| prop(t, *item, each)).collect::<Option<Vec<_>>>()?),
        (TypeKind::TaggedEnum { .. }, Value::Record(items)) => {
            let Some(Value::Text(tag)) = items.first() else {
                return None;
            };
            let (_, variant) = t.find_variant(ty, tag)?;
            let fields = t.variant_fields_range(variant.fields)?;
            if fields.len().checked_add(1) != Some(items.len()) {
                return None;
            }
            let mut named = BTreeMap::new();
            named.insert("case".to_owned(), Prop::Text(tag.clone()));
            for (field, item) in fields.iter().zip(items.iter().skip(1)) {
                let fname = t.string(field.name)?;
                if fname == "case" {
                    return None;
                }
                named.insert(fname.to_owned(), prop(t, field.ty, item)?);
            }
            Prop::Fields(named)
        }
        _ => return None,
    })
}

/// A tracked event's properties as the text of a JSON object, each field
/// by its name, in the order of the names ([`prop_json`]). No properties
/// is `{}`.
pub fn props_json(props: &BTreeMap<String, Prop>) -> String {
    let mut out = String::new();
    write_fields(&mut out, props);
    out
}

/// One property as the text of a JSON value: text, a yes or no and a list
/// as themselves; a number as a whole number when it is one within 2^53,
/// else as the shortest digits that read back as it; a moment as text to
/// the millisecond in UTC (`2100-01-01T00:00:00.000Z`, [`moment_text`]),
/// or its milliseconds when its year is not one that form writes (before
/// 0000 or after 9999); none as `null`; fields as an object.
pub fn prop_json(prop: &Prop) -> String {
    let mut out = String::new();
    write_prop(&mut out, prop);
    out
}

fn write_prop(out: &mut String, prop: &Prop) {
    match prop {
        Prop::Text(text) => write_text(out, text),
        Prop::Bool(yes) => out.push_str(if *yes { "true" } else { "false" }),
        Prop::Number(number) => write_number(out, number.get()),
        Prop::Moment(millis) => match moment_text(*millis) {
            Some(text) => write_text(out, &text),
            None => {
                let _ = write!(out, "{millis}");
            }
        },
        Prop::None => out.push_str("null"),
        Prop::List(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                write_prop(out, item);
            }
            out.push(']');
        }
        Prop::Fields(fields) => write_fields(out, fields),
    }
}

fn write_fields(out: &mut String, fields: &BTreeMap<String, Prop>) {
    out.push('{');
    for (at, (name, prop)) in fields.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        write_text(out, name);
        out.push(':');
        write_prop(out, prop);
    }
    out.push('}');
}

/// Text as a JSON string: a quote and a backslash escaped, the five
/// control characters JSON names by a letter as that letter, every other
/// control character below U+0020 as `\u00` and two lowercase hex digits,
/// and everything else as it is.
fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A number as JSON: a whole one within 2^53 as its digits; any other as
/// the shortest digits that read back as it, laid out as a JSON writer
/// lays them out (`ryu`, which `serde_json` uses): with a point and a
/// trailing `.0` while it has at most 16 digits before the point, with
/// leading zeros after `0.` down to four of them, and with an exponent
/// (`1e20`, `1.5e-7`) otherwise. A number is always finite; `null` stands
/// for one that is not.
fn write_number(out: &mut String, n: f64) {
    if n.fract() == 0.0 && n.abs() <= EXACT_WHOLE {
        // Whole and within 2^53, so the cast is exact.
        #[allow(clippy::cast_possible_truncation)]
        let whole = n as i64;
        let _ = write!(out, "{whole}");
        return;
    }
    if !n.is_finite() {
        out.push_str("null");
        return;
    }
    // The shortest digits that read back as `n`, with the power of ten of
    // the first: `1.2345e3`.
    let shortest = format!("{n:e}");
    let (negative, unsigned) = match shortest.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, shortest.as_str()),
    };
    let Some((mantissa, exponent)) = unsigned.split_once('e') else {
        out.push_str("null");
        return;
    };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let Ok(first) = exponent.parse::<i64>() else {
        out.push_str("null");
        return;
    };
    let Ok(length) = i64::try_from(digits.len()) else {
        out.push_str("null");
        return;
    };
    // `n` is `digits` times ten to `k`, and ten to `kk - 1` is at most `n`
    // and ten to `kk` more than it.
    let kk = first.saturating_add(1);
    let k = kk.saturating_sub(length);
    if negative {
        out.push('-');
    }
    let split = usize::try_from(kk).unwrap_or(0);
    if (0..=16).contains(&kk) && k >= 0 {
        out.push_str(&digits);
        out.extend(core::iter::repeat_n('0', usize::try_from(k).unwrap_or(0)));
        out.push_str(".0");
    } else if (1..=16).contains(&kk) {
        out.push_str(digits.get(..split).unwrap_or_default());
        out.push('.');
        out.push_str(digits.get(split..).unwrap_or_default());
    } else if (-4..=0).contains(&kk) {
        out.push_str("0.");
        out.extend(core::iter::repeat_n('0', usize::try_from(kk.saturating_neg()).unwrap_or(0)));
        out.push_str(&digits);
    } else {
        out.push_str(digits.get(..1).unwrap_or_default());
        if length > 1 {
            out.push('.');
            out.push_str(digits.get(1..).unwrap_or_default());
        }
        let _ = write!(out, "e{}", kk.saturating_sub(1));
    }
}

/// `millis` since the epoch as UTC text to the millisecond
/// (`2100-01-01T00:00:00.000Z`), or none when its year is before 0000 or
/// after 9999. The calendar is the proleptic Gregorian one, by days from
/// the epoch (Howard Hinnant's `civil_from_days`).
pub fn moment_text(millis: i64) -> Option<String> {
    const DAY: i64 = 86_400_000;
    let days = millis.div_euclid(DAY);
    let time = millis.rem_euclid(DAY);
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    // The day of the era, 0 to 146096: every step below stays small.
    let doe = z.rem_euclid(146_097);
    let yoe = doe.checked_sub(doe / 1_460)?.checked_add(doe / 36_524)?.checked_sub(doe / 146_096)? / 365;
    let doy = doe.checked_sub(yoe.checked_mul(365)?.checked_add(yoe / 4)?.checked_sub(yoe / 100)?)?;
    let mp = doy.checked_mul(5)?.checked_add(2)? / 153;
    let day = doy.checked_sub(mp.checked_mul(153)?.checked_add(2)? / 5)?.checked_add(1)?;
    let month = if mp < 10 { mp.checked_add(3)? } else { mp.checked_sub(9)? };
    let year = yoe.checked_add(era.checked_mul(400)?)?.checked_add(i64::from(month <= 2))?;
    if !(0..=9_999).contains(&year) {
        return None;
    }
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        time / 3_600_000,
        time / 60_000 % 60,
        time / 1_000 % 60,
        time % 1_000,
    ))
}

/// Parses an ISO 8601 date or UTC/offset timestamp into whole milliseconds
/// since the Unix epoch, the inverse of [`moment_text`]: accepts
/// `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM`, `YYYY-MM-DDTHH:MM:SS`, and fractional
/// seconds (1 to 9 digits, truncated to milliseconds) with a `Z` or
/// `±HH:MM` / `±HHMM` offset. Returns `None` for invalid calendar dates,
/// out-of-range times, missing timezones on datetimes, or other text.
pub fn parse_moment_text(text: &str) -> Option<i64> {
    const DAY: i64 = 86_400_000;
    let bytes = text.as_bytes();
    if bytes.len() < 10 {
        return None;
    }
    if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return None;
    }
    let year = parse_ascii_digits(bytes.get(0..4)?)?;
    let month = parse_ascii_digits(bytes.get(5..7)?)?;
    let day = parse_ascii_digits(bytes.get(8..10)?)?;
    let max_day = days_in_month(year, month)?;
    if day < 1 || day > max_day {
        return None;
    }
    // Proleptic Gregorian days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    let y = if month <= 2 { year.checked_sub(1)? } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if month > 2 { month.checked_sub(3)? } else { month.checked_add(9)? };
    let doy = mp
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(day)?
        .checked_sub(1)?;
    let doe = yoe
        .checked_mul(365)?
        .checked_add(yoe.checked_div(4)?)?
        .checked_sub(yoe.checked_div(100)?)?
        .checked_add(doy)?;
    let days = era.checked_mul(146_097)?.checked_add(doe)?.checked_sub(719_468)?;
    let day_ms = days.checked_mul(DAY)?;
    if bytes.len() == 10 {
        return Some(day_ms);
    }
    if !matches!(bytes.get(10), Some(b'T' | b't' | b' ')) {
        return None;
    }
    let hour = parse_ascii_digits(bytes.get(11..13)?)?;
    if bytes.get(13) != Some(&b':') {
        return None;
    }
    let minute = parse_ascii_digits(bytes.get(14..16)?)?;
    if hour > 23 || minute > 59 {
        return None;
    }
    let mut pos: usize = 16;
    let mut second: i64 = 0;
    let mut millis: i64 = 0;
    if bytes.get(pos) == Some(&b':') {
        let sec_end = pos.checked_add(3)?;
        let sec_start = pos.checked_add(1)?;
        second = parse_ascii_digits(bytes.get(sec_start..sec_end)?)?;
        if second > 59 {
            return None;
        }
        pos = sec_end;
        if bytes.get(pos) == Some(&b'.') {
            pos = pos.checked_add(1)?;
            let frac_start = pos;
            while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                pos = pos.checked_add(1)?;
            }
            let frac_len = pos.checked_sub(frac_start)?;
            if frac_len == 0 || frac_len > 9 {
                return None;
            }
            let frac = bytes.get(frac_start..pos)?;
            let d0 = i64::from(frac.first()?.checked_sub(b'0')?);
            let d1 = i64::from(frac.get(1).copied().unwrap_or(b'0').checked_sub(b'0')?);
            let d2 = i64::from(frac.get(2).copied().unwrap_or(b'0').checked_sub(b'0')?);
            millis = d0.checked_mul(100)?.checked_add(d1.checked_mul(10)?)?.checked_add(d2)?;
        }
    }
    let tz = bytes.get(pos..)?;
    let offset_ms = match tz {
        [b'Z'] | [b'z'] => 0_i64,
        [sign @ (b'+' | b'-'), h0, h1, b':', m0, m1] | [sign @ (b'+' | b'-'), h0, h1, m0, m1] => {
            let tz_hour = parse_ascii_digits(&[*h0, *h1])?;
            let tz_min = parse_ascii_digits(&[*m0, *m1])?;
            if tz_hour > 23 || tz_min > 59 {
                return None;
            }
            let mag = tz_hour.checked_mul(3_600_000)?.checked_add(tz_min.checked_mul(60_000)?)?;
            if *sign == b'+' { mag } else { mag.checked_neg()? }
        }
        _ => return None,
    };
    let time_ms = hour
        .checked_mul(3_600_000)?
        .checked_add(minute.checked_mul(60_000)?)?
        .checked_add(second.checked_mul(1_000)?)?
        .checked_add(millis)?;
    day_ms.checked_add(time_ms)?.checked_sub(offset_ms)
}

fn parse_ascii_digits(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() {
        return None;
    }
    let mut value: i64 = 0;
    for byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        let digit = i64::from(byte.checked_sub(b'0')?);
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

fn days_in_month(year: i64, month: i64) -> Option<i64> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => {
            let leap = year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0);
            Some(if leap { 29 } else { 28 })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use primer_plan::{Builder, Place, Plan, Provides};

    use super::*;
    use crate::effect::Id;
    use crate::record::{Cause, RecordId};
    use crate::tally::{PERSON, TRACK};

    /// The test clock's moment, 2100-01-01 at midnight UTC.
    const T0: i64 = 4_102_444_800_000;

    /// The told send of `send` with `fields`, as a step makes it.
    fn sent(send: ExternId, fields: Vec<Value>) -> Sent {
        Sent { id: Id { record: RecordId(1), generation: 0, counter: 0 }, send, fields, cause: None }
    }

    /// A plan with the library sends a Stillwater-like Experience uses, as
    /// their libraries declare them: `nuxie/person`'s `track(name)` (a call
    /// with no props), `nuxie/goals`' `goal(name, event?, segment?,
    /// within)` and `nuxie/experiments`' `exposed(name)`; the app's own
    /// `send server track(name: string)`; and the library's `track` again
    /// with props of a shape that holds every kind of value. The plan, the
    /// plain `track`, `goal`, `exposed`, the app's `track`, the `track`
    /// with props, and the enum type of the shape's `tier`. The tables are
    /// a loaded plan's, which alone hold an enum's words in text order.
    #[allow(clippy::type_complexity)]
    fn plan() -> (Tables, ExternId, ExternId, ExternId, ExternId, ExternId, TypeId) {
        let mut b = Builder::new("app", "events", 1);
        let text = b.text();
        let number = b.number();
        let boolean = b.boolean();
        let duration = b.duration();
        let moment = b.moment();
        let tier = b.enumeration(&["basic", "pro"]);
        let maybe_text = b.optional(text);
        let tags = b.list(text);
        let card = b.shape(&[("last4", text)]);
        let seats = b.ty(TypeKind::Map { key: tier, value: number });
        let bought = b.shape(&[
            ("plan", text),
            ("seats", number),
            ("trial", boolean),
            ("tier", tier),
            ("waited", duration),
            ("at", moment),
            ("coupon", maybe_text),
            ("note", maybe_text),
            ("tags", tags),
            ("card", card),
            ("by_tier", seats),
        ]);
        let plain = b.declare_told(TRACK, &[("name", text)], Place::Server);
        b.answered_by_library(plain, PERSON);
        let goal = b.declare_told("goal", &[("name", text), ("event", maybe_text), ("segment", maybe_text), ("within", duration)], Place::Server);
        b.answered_by_library(goal, "nuxie/goals");
        let exposed = b.declare_told("exposed", &[("name", text)], Place::Server);
        b.answered_by_library(exposed, "nuxie/experiments");
        let own = b.declare_told(TRACK, &[("name", text)], Place::Server);
        let with_props = b.declare_told(TRACK, &[("name", text), ("props", bought)], Place::Server);
        b.answered_by_library(with_props, PERSON);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        (plan.tables().clone(), plain, goal, exposed, own, with_props, tier)
    }

    fn text(value: &str) -> Prop {
        Prop::Text(value.to_owned())
    }

    fn number(n: f64) -> Prop {
        Prop::Number(Number::new(n).unwrap())
    }

    /// Oracle: Stillwater's source (`primer-compile/fixtures/stillwater`),
    /// whose `close` writes `track("paywall_closed")` with no props, and
    /// the library's declaration, `send server track(name: string, props?)`.
    #[test]
    fn a_track_with_no_props_is_an_event_of_its_name_with_none() {
        let (t, plain, ..) = plan();
        assert_eq!(tracked_event(&t, &sent(plain, vec![Value::text("paywall_closed")])), Some(Tracked { name: "paywall_closed".to_owned(), props: BTreeMap::new() }));
    }

    /// A track a task's firing made is still an event of hers: which host
    /// makes it is the host's to decide, not this module's.
    #[test]
    fn a_task_fired_track_is_an_event_all_the_same() {
        let (t, plain, ..) = plan();
        let mut fired = sent(plain, vec![Value::text("pro_kept")]);
        fired.cause = Some(Cause { task: primer_plan::TaskId(0), armed: crate::Moment(0), due: crate::Moment(0), index: 0 });
        assert_eq!(tracked_event(&t, &fired).map(|event| event.name), Some("pro_kept".to_owned()));
    }

    /// Oracle: S5's ruling, E1 and G1: `exposed` and `goal` reach no event
    /// path; Stillwater's source writes both, with these arguments.
    #[test]
    fn goal_and_exposed_are_none() {
        let (t, _, goal, exposed, ..) = plan();
        let fourteen_days = Value::Duration(14 * 86_400_000);
        let goal = sent(goal, vec![Value::text("purchased"), Value::some(Value::text("$purchase_completed")), Value::None, fourteen_days]);
        assert_eq!(tracked_event(&t, &goal), None);
        assert_eq!(tracked_event(&t, &sent(exposed, vec![Value::text("headline")])), None);
    }

    /// Oracle: the language's rule that a `source` or `send` line of the
    /// app's own is the app's to answer (SKILL.md), so its `track` is not
    /// Nuxie's event, however it is named.
    #[test]
    fn an_apps_own_send_named_track_is_none() {
        let (t, _, _, _, own, ..) = plan();
        assert_eq!(tracked_event(&t, &sent(own, vec![Value::text("bought")])), None);
    }

    /// Oracle: the module's table of what each kind of value becomes,
    /// written out field by field for the shape built here.
    #[test]
    fn a_tracks_props_are_its_fields_by_name() {
        let (t, .., with_props, _) = plan();
        let props = Value::Record(vec![
            Value::text("annual"),
            Value::number(2.0).unwrap(),
            Value::Bool(true),
            Value::text("pro"),
            Value::Duration(90_000),
            Value::Moment(T0),
            Value::some(Value::text("SPRING")),
            Value::None,
            Value::List(vec![Value::text("a"), Value::text("b")]),
            Value::Record(vec![Value::text("4242")]),
            Value::Record(vec![Value::number(1.0).unwrap(), Value::number(3.0).unwrap()]),
        ]);
        let tracked = tracked_event(&t, &sent(with_props, vec![Value::text("bought"), props])).unwrap();
        assert_eq!(tracked.name, "bought");
        let expected: BTreeMap<String, Prop> = [
            ("plan", text("annual")),
            ("seats", number(2.0)),
            ("trial", Prop::Bool(true)),
            ("tier", text("pro")),
            ("waited", number(90_000.0)),
            ("at", Prop::Moment(T0)),
            ("coupon", text("SPRING")),
            ("note", Prop::None),
            ("tags", Prop::List(vec![text("a"), text("b")])),
            ("card", Prop::Fields([("last4".to_owned(), text("4242"))].into())),
            ("by_tier", Prop::Fields([("basic".to_owned(), number(1.0)), ("pro".to_owned(), number(3.0))].into())),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
        assert_eq!(tracked.props, expected);
    }

    /// A `track` whose props do not read as their declared type is none:
    /// no event is made of arguments the plan does not say.
    /// Oracle: an enum's value is its word, and a map keyed by an enum
    /// holds its values in the UTF-16 text order of its words, whatever
    /// order the list is written in (the plan format spec, Values).
    #[test]
    fn an_enums_word_and_a_maps_keys_are_read_by_their_words() {
        let mut b = Builder::new("app", "events", 1);
        let name = b.text();
        let count = b.number();
        let tier = b.enumeration(&["pro", "basic"]);
        let seats = b.ty(TypeKind::Map { key: tier, value: count });
        let props = b.shape(&[("tier", tier), ("by_tier", seats)]);
        let with_props = b.declare_told(TRACK, &[("name", name), ("props", props)], Place::Server);
        b.answered_by_library(with_props, PERSON);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let t = plan.tables();
        let given = |word: &str| {
            let by_tier = Value::Record(vec![Value::number(1.0).unwrap(), Value::number(3.0).unwrap()]);
            tracked_event(&t, &sent(with_props, vec![Value::text("bought"), Value::Record(vec![Value::text(word), by_tier])]))
        };
        let expected: BTreeMap<String, Prop> = [
            ("tier".to_owned(), text("pro")),
            ("by_tier".to_owned(), Prop::Fields([("basic".to_owned(), number(1.0)), ("pro".to_owned(), number(3.0))].into())),
        ]
        .into();
        assert_eq!(given("pro").map(|event| event.props), Some(expected), "basic before pro, as text orders them");
        assert_eq!(given("gold"), None, "a word that is none of the enum's");
    }

    #[test]
    fn props_that_are_not_their_type_are_none() {
        let (t, .., with_props, _) = plan();
        assert_eq!(tracked_event(&t, &sent(with_props, vec![Value::text("bought"), Value::text("not a shape")])), None);
        assert_eq!(tracked_event(&t, &sent(with_props, vec![Value::Bool(true), Value::Record(vec![])])), None);
        assert_eq!(tracked_event(&t, &sent(with_props, vec![Value::text("bought"), Value::Record(vec![Value::text("annual")])])), None, "a shape short of fields");
    }

    /// Oracle: the repository's internal event convention, a leading `$`
    /// (`AGENTS.md`), and S5a's test of the same names.
    #[test]
    fn a_name_nuxie_keeps_for_its_own_events_is_none() {
        let (t, plain, ..) = plan();
        assert!(reserved("$purchase_completed"));
        assert_eq!(tracked_event(&t, &sent(plain, vec![Value::text("$purchase_completed")])), None);
        for name in ["started", "pro_kept", "pro_lapsed", "purchase$", ""] {
            assert!(!reserved(name), "{name}");
            assert_eq!(tracked_event(&t, &sent(plain, vec![Value::text(name)])).map(|event| event.name), Some(name.to_owned()));
        }
    }

    /// Oracle: the calendar, as Python's `datetime` gives these moments: the
    /// epoch, the test's clock, a leap day and its last millisecond, the
    /// millisecond before the epoch and the last one of 9999; a moment past
    /// that has no text (S5a's test, carried).
    #[test]
    fn a_moment_is_utc_text_to_the_millisecond() {
        for (millis, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (T0, "2100-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (951_868_799_999, "2000-02-29T23:59:59.999Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(moment_text(millis).as_deref(), Some(text), "{millis}");
        }
        assert_eq!(moment_text(253_402_300_800_000), None);
        assert_eq!(moment_text(i64::MIN), None);
        // The first moment that has text, as JavaScript's `Date.UTC` gives
        // it, and the one before.
        assert_eq!(moment_text(-62_167_219_200_000).as_deref(), Some("0000-01-01T00:00:00.000Z"));
        assert_eq!(moment_text(-62_167_219_200_001), None);
        assert_eq!(moment_text(i64::MAX), None);
    }

    #[test]
    fn parse_moment_text_inverts_moment_text_and_reads_iso_forms() {
        for (millis, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (T0, "2100-01-01T00:00:00.000Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (951_868_799_999, "2000-02-29T23:59:59.999Z"),
            (-1, "1969-12-31T23:59:59.999Z"),
            (253_402_300_799_999, "9999-12-31T23:59:59.999Z"),
            (-62_167_219_200_000, "0000-01-01T00:00:00.000Z"),
        ] {
            assert_eq!(parse_moment_text(text), Some(millis), "{text}");
            assert_eq!(moment_text(millis).as_deref(), Some(text));
        }
        // Standard ISO 8601 variants: date-only, without fractional seconds,
        // short/long fractional seconds, and timezone offsets.
        assert_eq!(parse_moment_text("2100-01-01"), Some(T0));
        assert_eq!(parse_moment_text("2100-01-01T00:00:00Z"), Some(T0));
        assert_eq!(parse_moment_text("2100-01-01T00:00Z"), Some(T0));
        assert_eq!(parse_moment_text("2100-01-01T00:00:00.5Z"), Some(T0 + 500));
        assert_eq!(parse_moment_text("2100-01-01T00:00:00.123456Z"), Some(T0 + 123));
        assert_eq!(parse_moment_text("2100-01-01T09:00:00+09:00"), Some(T0));
        assert_eq!(parse_moment_text("2099-12-31T19:00:00-05:00"), Some(T0));
        assert_eq!(parse_moment_text("2100-01-01T09:00:00+0900"), Some(T0));
        // Invalid dates, missing timezone on datetime, and plain text fail.
        for bad in [
            "",
            "not-a-date",
            "2025-02-29",
            "2025-02-30T00:00:00Z",
            "2025-13-01T00:00:00Z",
            "2025-01-01T24:00:00Z",
            "2025-01-01T00:60:00Z",
            "2025-01-01T00:00:60Z",
            "2025-01-01T00:00:00",
            "2025-01-01T00:00:00.Z",
            "2025-01-01T00:00:00Zextra",
            "1735689600",
        ] {
            assert_eq!(parse_moment_text(bad), None, "{bad}");
        }
    }

    /// Oracle: S5a's table of what each property becomes in JSON, pinned
    /// there against `serde_json`'s values, here as the compact text that
    /// writer gives them, fields in the order of their names.
    #[test]
    fn props_become_json_by_field_name() {
        let props: BTreeMap<String, Prop> = [
            ("plan", text("annual")),
            ("seats", number(2.0)),
            ("share", number(0.5)),
            ("trial", Prop::Bool(true)),
            ("at", Prop::Moment(T0)),
            ("far", Prop::Moment(253_402_300_800_000)),
            ("note", Prop::None),
            ("tags", Prop::List(vec![text("a")])),
            ("card", Prop::Fields([("last4".to_owned(), text("4242"))].into())),
        ]
        .into_iter()
        .map(|(name, prop)| (name.to_owned(), prop))
        .collect();
        assert_eq!(
            props_json(&props),
            r#"{"at":"2100-01-01T00:00:00.000Z","card":{"last4":"4242"},"far":253402300800000,"note":null,"plan":"annual","seats":2,"share":0.5,"tags":["a"],"trial":true}"#
        );
        assert_eq!(props_json(&BTreeMap::new()), "{}");
    }

    /// Oracle: JSON's string grammar (RFC 8259, section 7) as `serde_json`
    /// writes it: the two characters that must be escaped, the five
    /// control characters with a letter, other control characters as
    /// `\u00` and lowercase hex, and everything else, a slash and text
    /// past ASCII among it, as it is.
    #[test]
    fn text_is_a_json_string() {
        assert_eq!(prop_json(&text("say \"hi\"\\")), r#""say \"hi\"\\""#);
        assert_eq!(prop_json(&text("\u{08}\u{0C}\n\r\t")), r#""\b\f\n\r\t""#);
        assert_eq!(prop_json(&text("\u{00}\u{1F}\u{7F}")), "\"\\u0000\\u001f\u{7F}\"");
        assert_eq!(prop_json(&text("a/b é 東")), "\"a/b é 東\"");
    }

    /// Oracle: `serde_json`'s numbers: a whole `f64` within 2^53 as an
    /// integer (S5a's rule), and any other as `ryu` lays out its shortest
    /// digits (`ryu`'s `format64`: a point while it has at most 16 digits
    /// before it, down to four zeros after `0.`, an exponent with no `+`
    /// past either).
    #[test]
    fn a_number_is_written_as_a_json_writer_writes_it() {
        for (n, written) in [
            (2.0, "2"),
            (-0.0, "0"),
            (-3.0, "-3"),
            (9_007_199_254_740_992.0, "9007199254740992"),
            (9_007_199_254_740_994.0, "9007199254740994.0"),
            (1e20, "1e20"),
            (1.5e300, "1.5e300"),
            (0.5, "0.5"),
            (-1.25, "-1.25"),
            (123.456, "123.456"),
            (0.1, "0.1"),
            (0.0001, "0.0001"),
            (0.00001, "0.00001"),
            (1.5e-7, "1.5e-7"),
            (1e-7, "1e-7"),
        ] {
            assert_eq!(prop_json(&number(n)), written, "{n:e}");
        }
    }

    /// Oracle: the library's declaration, `send server
    /// update_customer(attributes)`, called with a shape holding every
    /// kind of value (text, enum, number, yes/no, optional, moment, duration,
    /// list, map, and nested shape): each field is a property of hers by its
    /// name, the empty optional with no value, a moment as UTC ISO 8601 text,
    /// a duration as whole milliseconds, and the event that carries them is
    /// Nuxie's `$customer_updated` with them under `$set`. It is no track:
    /// `tracked_event` gives none. An app's own send of the same name writes
    /// nothing on her.
    #[test]
    fn a_customer_write_is_its_fields_under_set() {
        let mut b = Builder::new("app", "events", 1);
        let text_ty = b.text();
        let number_ty = b.number();
        let boolean_ty = b.boolean();
        let goal_ty = b.enumeration(&["calm", "sleep"]);
        let duration_ty = b.duration();
        let moment_ty = b.moment();
        let maybe_text_ty = b.optional(text_ty);
        let list_ty = b.list(text_ty);
        let maybe_list_ty = b.optional(list_ty);
        let scores_ty = b.ty(TypeKind::Map { key: goal_ty, value: number_ty });
        let address_ty = b.shape(&[("city", text_ty), ("tags", list_ty)]);
        let profile = b.shape(&[
            ("name", text_ty),
            ("goal", goal_ty),
            ("minutes", number_ty),
            ("reminders", boolean_ty),
            ("coach", maybe_text_ty),
            ("note", maybe_text_ty),
            ("waited", duration_ty),
            ("onboarded_at", moment_ty),
            ("goals", list_ty),
            ("maybe_goals", maybe_list_ty),
            ("scores", scores_ty),
            ("address", address_ty),
        ]);
        let write = b.declare_told(UPDATE_CUSTOMER, &[(ATTRIBUTES, profile)], Place::Server);
        b.answered_by_library(write, PERSON);
        let own = b.declare_told(UPDATE_CUSTOMER, &[(ATTRIBUTES, profile)], Place::Server);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let t = plan.tables();
        let value = Value::Record(vec![
            Value::text("Maya"),
            Value::text("calm"),
            Value::number(10.0).unwrap(),
            Value::Bool(true),
            Value::None,
            Value::some(Value::text("morning")),
            Value::Duration(600_000),
            Value::Moment(T0),
            Value::List(vec![Value::text("calm"), Value::text("sleep")]),
            Value::some(Value::List(vec![Value::text("focus")])),
            Value::Record(vec![Value::number(2.0).unwrap(), Value::number(5.0).unwrap()]),
            Value::Record(vec![Value::text("Lisbon"), Value::List(vec![Value::text("home")])]),
        ]);
        let expected: BTreeMap<String, Prop> = [
            ("name", text("Maya")),
            ("goal", text("calm")),
            ("minutes", number(10.0)),
            ("reminders", Prop::Bool(true)),
            ("coach", Prop::None),
            ("note", text("morning")),
            ("waited", number(600_000.0)),
            ("onboarded_at", Prop::Moment(T0)),
            ("goals", Prop::List(vec![text("calm"), text("sleep")])),
            ("maybe_goals", Prop::List(vec![text("focus")])),
            ("scores", Prop::Fields([("calm".to_owned(), number(2.0)), ("sleep".to_owned(), number(5.0))].into())),
            (
                "address",
                Prop::Fields([("city".to_owned(), text("Lisbon")), ("tags".to_owned(), Prop::List(vec![text("home")]))].into()),
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
        let made = sent(write, vec![value.clone()]);
        assert_eq!(customer_written(t, &made), Some(expected.clone()));
        assert_eq!(
            customer_update(t, &made),
            Some(Tracked { name: "$customer_updated".to_owned(), props: [("$set".to_owned(), Prop::Fields(expected))].into() })
        );
        assert_eq!(
            props_json(&customer_update(t, &made).unwrap().props),
            r#"{"$set":{"address":{"city":"Lisbon","tags":["home"]},"coach":null,"goal":"calm","goals":["calm","sleep"],"maybe_goals":["focus"],"minutes":10,"name":"Maya","note":"morning","onboarded_at":"2100-01-01T00:00:00.000Z","reminders":true,"scores":{"calm":2,"sleep":5},"waited":600000}}"#
        );
        assert_eq!(tracked_event(t, &made), None);
        assert_eq!(customer_written(t, &sent(own, vec![value])), None);
        // A value that does not match the shape still gives none.
        assert_eq!(customer_written(t, &sent(write, vec![Value::text("not a shape")])), None);
    }

    /// Oracle: the library's declaration, `send server unset_customer(names: string[])`,
    /// removes every named property in order and carries them as Nuxie's
    /// `$customer_updated` event under `$unset`. An empty list produces no
    /// event; repeated names stay as written. It is no track and no write:
    /// `tracked_event` and `customer_written` give none. An app's own send of
    /// the same name removes nothing on her.
    #[test]
    fn a_customer_unset_is_its_names_under_unset() {
        let mut b = Builder::new("app", "events", 1);
        let text_ty = b.text();
        let names_ty = b.list(text_ty);
        let unset = b.declare_told(UNSET_CUSTOMER, &[(UNSET_NAMES, names_ty)], Place::Server);
        b.answered_by_library(unset, PERSON);
        let own = b.declare_told(UNSET_CUSTOMER, &[(UNSET_NAMES, names_ty)], Place::Server);
        let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
        let t = plan.tables();

        let one = sent(unset, vec![Value::List(vec![Value::text("goal")])]);
        assert_eq!(customer_unset_names(t, &one), Some(vec!["goal".to_owned()]));
        assert_eq!(
            customer_unset(t, &one),
            Some(Tracked {
                name: "$customer_updated".to_owned(),
                props: [("$unset".to_owned(), Prop::List(vec![text("goal")]))].into(),
            })
        );
        assert_eq!(props_json(&customer_unset(t, &one).unwrap().props), r#"{"$unset":["goal"]}"#);
        assert_eq!(tracked_event(t, &one), None);
        assert_eq!(customer_written(t, &one), None);

        let many = sent(unset, vec![Value::List(vec![Value::text("goal"), Value::text("reminder_time"), Value::text("level")])]);
        assert_eq!(
            customer_unset_names(t, &many),
            Some(vec!["goal".to_owned(), "reminder_time".to_owned(), "level".to_owned()])
        );
        assert_eq!(
            props_json(&customer_unset(t, &many).unwrap().props),
            r#"{"$unset":["goal","reminder_time","level"]}"#
        );

        let repeated = sent(unset, vec![Value::List(vec![Value::text("goal"), Value::text("goal")])]);
        assert_eq!(customer_unset_names(t, &repeated), Some(vec!["goal".to_owned(), "goal".to_owned()]));
        assert_eq!(props_json(&customer_unset(t, &repeated).unwrap().props), r#"{"$unset":["goal","goal"]}"#);

        let empty = sent(unset, vec![Value::List(Vec::new())]);
        assert_eq!(customer_unset_names(t, &empty), Some(Vec::new()));
        assert_eq!(customer_unset(t, &empty), None);

        assert_eq!(customer_unset_names(t, &sent(own, vec![Value::List(vec![Value::text("goal")])])), None);
        assert_eq!(customer_unset_names(t, &sent(unset, vec![Value::text("goal")])), None);
        assert_eq!(customer_unset_names(t, &sent(unset, vec![Value::List(vec![Value::Bool(true)])])), None);
    }

    #[test]
    fn plan_experiments_reads_splits_and_holdouts() {
        use primer_plan::{Builder, Place, Provides};

        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let opt_text = b.optional(text);
        let num = b.number();
        let opt_num = b.optional(num);
        let assigned = b.declare_untyped_source(
            ASSIGNED,
            &[("name", text), ("split", opt_text), ("holdout", opt_num)],
            Place::Server,
        );
        b.answered_by_library(assigned, EXPERIMENTS);

        // 1. Even split, no holdout, 3 cases -> 33.34, 33.33, 33.33.
        let r1 = b.read_row("r1", assigned);
        let e3 = b.enumeration(&["a", "b", "c"]);
        b.read_answer(r1, e3);
        b.read_arguments(r1, 3, |e| {
            e.text("three_even").none().none();
        });

        // 2. Custom split 72 18 with holdout 10 -> 72, 18, 10 (holdout last).
        let r2 = b.read_row("r2", assigned);
        let e2 = b.enumeration(&["calm", "sleep"]);
        let opt_e2 = b.optional(e2);
        b.read_answer(r2, opt_e2);
        b.read_arguments(r2, 3, |e| {
            e.text("headline").text("72 18").some().number(10.0).some();
        });

        // 3. Even split with holdout 10, 2 cases -> 45, 45, 10.
        let r3 = b.read_row("r3", assigned);
        b.read_answer(r3, opt_e2);
        b.read_arguments(r3, 3, |e| {
            e.text("even_holdout").none().number(10.0).some();
        });

        // 4. Even split with holdout 99, 2 cases -> 0.5, 0.5, 99.
        let r4 = b.read_row("r4", assigned);
        b.read_answer(r4, opt_e2);
        b.read_arguments(r4, 3, |e| {
            e.text("high_holdout").none().number(99.0).some();
        });

        // 5. Custom split 80 20 with no holdout -> 80, 20.
        let r5 = b.read_row("r5", assigned);
        b.read_answer(r5, e2);
        b.read_arguments(r5, 3, |e| {
            e.text("no_holdout").text("80 20").some().none();
        });

        // 6. Invalid total (80 + 20 + 10 != 100) is skipped.
        let r6 = b.read_row("r6", assigned);
        b.read_answer(r6, opt_e2);
        b.read_arguments(r6, 3, |e| {
            e.text("bad_total").text("80 20").some().number(10.0).some();
        });

        let plan = Plan::load(
            b.finish(),
            &Provides::new([] as [&str; 0]).performing([(ASSIGNED, Place::Server)]),
        )
        .expect("plan loads");
        let found = plan_experiments(&plan);
        assert_eq!(
            found,
            vec![
                PlanExperiment {
                    name: "three_even".to_owned(),
                    variants: vec![
                        PlanExperimentVariant { id: "a".to_owned(), percentage: 33.34, is_holdout: false },
                        PlanExperimentVariant { id: "b".to_owned(), percentage: 33.33, is_holdout: false },
                        PlanExperimentVariant { id: "c".to_owned(), percentage: 33.33, is_holdout: false },
                    ],
                },
                PlanExperiment {
                    name: "headline".to_owned(),
                    variants: vec![
                        PlanExperimentVariant { id: "calm".to_owned(), percentage: 72.0, is_holdout: false },
                        PlanExperimentVariant { id: "sleep".to_owned(), percentage: 18.0, is_holdout: false },
                        PlanExperimentVariant { id: HOLDOUT_VARIANT_ID.to_owned(), percentage: 10.0, is_holdout: true },
                    ],
                },
                PlanExperiment {
                    name: "even_holdout".to_owned(),
                    variants: vec![
                        PlanExperimentVariant { id: "calm".to_owned(), percentage: 45.0, is_holdout: false },
                        PlanExperimentVariant { id: "sleep".to_owned(), percentage: 45.0, is_holdout: false },
                        PlanExperimentVariant { id: HOLDOUT_VARIANT_ID.to_owned(), percentage: 10.0, is_holdout: true },
                    ],
                },
                PlanExperiment {
                    name: "high_holdout".to_owned(),
                    variants: vec![
                        PlanExperimentVariant { id: "calm".to_owned(), percentage: 0.5, is_holdout: false },
                        PlanExperimentVariant { id: "sleep".to_owned(), percentage: 0.5, is_holdout: false },
                        PlanExperimentVariant { id: HOLDOUT_VARIANT_ID.to_owned(), percentage: 99.0, is_holdout: true },
                    ],
                },
                PlanExperiment {
                    name: "no_holdout".to_owned(),
                    variants: vec![
                        PlanExperimentVariant { id: "calm".to_owned(), percentage: 80.0, is_holdout: false },
                        PlanExperimentVariant { id: "sleep".to_owned(), percentage: 20.0, is_holdout: false },
                    ],
                },
            ]
        );
    }

    #[test]
    fn exposed_name_matches_only_experiments_library() {
        use primer_plan::{Builder, Place, Provides};

        let mut b = Builder::new("app", "exp", 1);
        let text = b.text();
        let lib_exposed = b.declare_told(EXPOSED, &[("name", text)], Place::Server);
        b.answered_by_library(lib_exposed, EXPERIMENTS);
        let own_exposed = b.declare_told(EXPOSED, &[("name", text)], Place::Server);
        let plan = Plan::load(b.finish(), &Provides::nothing()).expect("plan loads");
        let t = plan.tables();

        let sent_lib = sent(lib_exposed, vec![Value::text("headline")]);
        let sent_own = sent(own_exposed, vec![Value::text("headline")]);
        assert_eq!(exposed_name(t, &sent_lib), Some("headline"));
        assert_eq!(exposed_name(t, &sent_own), None);
    }
}
