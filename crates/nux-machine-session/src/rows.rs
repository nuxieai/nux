//! The effects of one call as flat rows, and what a session cannot carry.
//!
//! [`carry`] is the one place a session decides what it carries. Every
//! effect but `scene` becomes one row. A `scene` effect's writes become
//! engine operations held for the instance's driver ([`Held`]), never rows.
//! A write the session cannot carry stops it: the rows before that write
//! are kept and the reason is returned, and the session ends in
//! `engine.failed` (`session`). Nothing is dropped without that.

use primer_plan::compact_map::CompactMap;

use nux_machine::{CallId, Effect, Ending, NoteKind, OnStack, View};
use primer_plan::{AnsweredBy, ExternId, Place, Plan, Presentation, RowId, SlotId, Tables, TypeId, TypeKind, Value};
use nux_scene_driver::{Operation, surface_row_operations_with_roots};

/// One row of a call's effects.
#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Present {
        route: String,
        instance: u64,
        presentation: Presentation,
    },
    Pop {
        instance: u64,
    },
    Dismiss {
        reason: Option<String>,
    },
    Call {
        id: CallId,
        /// The `externs` row id in the plan's tables.
        extern_id: ExternId,
        ext: String,
        /// Library specifier (`"nux/store"`, `"acme/account"`, …) when the
        /// declaration comes from a shipped or external library, or `None` for
        /// local Experience declarations.
        library: Option<String>,
        awaited: bool,
        place: Place,
        /// What the call is made with ([`Argument`]).
        arguments: Vec<Argument>,
    },
    WakeAt {
        at: Option<i64>,
    },
    End {
        reason: Ending,
    },
    Note {
        kind: NoteKind,
    },
    HandOver,
    /// A step changed slots saved as the person goes (`Effect::Save`):
    /// their values now, each node at the top named by its slot
    /// ([`Argument`]), in slot order.
    /// The device owes the server the save (`Said::Saved`, in
    /// `nux-conversation`); the row is for the host to read.
    Save {
        values: Vec<Argument>,
    },
    /// Cross-surface transition on a native client (`Effect::OpenWebSurface`):
    /// the host opens the hosted `surface="web"` route with its named path
    /// parameters and current `persist` slot values while the native stack
    /// waits.
    OpenWebSurface {
        route: String,
        params: Vec<(String, String)>,
        query: String,
        persisted_state: Vec<Argument>,
    },
    /// Ephemeral client haptic actuation (`Effect::Haptic`).
    Haptic {
        preset: String,
        intensity: f32,
    },
}

/// One node of a call's arguments. The nodes are in pre-order: each
/// parameter of the declaration in its order, and right after a shape, a
/// map or a list, the nodes of what it holds, each with what it holds after
/// it. An optional is the value it holds, or [`ArgumentValue::None`].
#[derive(Clone, Debug, PartialEq)]
pub struct Argument {
    /// The parameter's name, a field's name in a shape, a key's name in a
    /// map, or empty for an item of a list.
    pub name: String,
    pub value: ArgumentValue,
}

/// The value of one node of a call's arguments.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgumentValue {
    Bool(bool),
    Number(f64),
    Text(String),
    /// An enum's value, by its name.
    Enum(String),
    /// An optional that holds nothing.
    None,
    /// Whole milliseconds.
    Duration(i64),
    /// Whole milliseconds since the Unix epoch.
    Moment(i64),
    /// A shape or a map, by its number of fields: that many nodes under it
    /// follow, each named.
    Shape(usize),
    /// A list, by its number of items: that many nodes under it follow,
    /// each unnamed.
    List(usize),
}

/// The nodes of `values`, a call's arguments in the order of the fields of
/// the declaration's parameter shape `params` ([`Argument`]); `None` when a
/// value is not of its parameter's type, which the loader refuses.
fn arguments(t: &Tables, params: TypeId, values: &[Value]) -> Option<Vec<Argument>> {
    let fields = t.fields_of(params)?;
    if fields.len() != values.len() {
        return None;
    }
    let top = fields.iter().zip(values).map(|(field, value)| Some((t.string(field.name)?, field.ty, value))).collect::<Option<Vec<_>>>()?;
    nodes(t, top)
}

/// The nodes of the slots a `save` effect carries, each at the top named by
/// its slot and read as its slot's type ([`Argument`]); `None` for a slot
/// the plan does not hold, or a value not of its slot's type, which the
/// loader refuses.
fn saved(t: &Tables, slots: &[(SlotId, Value)]) -> Option<Vec<Argument>> {
    let top = slots
        .iter()
        .map(|(slot, value)| {
            let row = t.slots.get(slot.index())?;
            Some((t.string(row.name)?, row.ty, value))
        })
        .collect::<Option<Vec<_>>>()?;
    nodes(t, top)
}

/// The nodes of `top`, each a name, a type and a value of it, in order,
/// and right after a shape, a map or a list, the nodes of what it holds
/// ([`Argument`]); `None` when a value is not of its type.
fn nodes<'t>(t: &'t Tables, top: Vec<(&'t str, TypeId, &Value)>) -> Option<Vec<Argument>> {
    let mut nodes = Vec::new();
    // What is still to be written, the next on top: a name, a type and a
    // value of it.
    let mut pending: Vec<(&str, TypeId, &Value)> = top.into_iter().rev().collect();
    while let Some((name, ty, value)) = pending.pop() {
        let node = match (t.type_kind(ty)?, value) {
            (TypeKind::Optional(_), Value::None) => ArgumentValue::None,
            (TypeKind::Optional(inner), Value::Some(held)) => {
                pending.push((name, *inner, held));
                continue;
            }
            (TypeKind::Boolean, Value::Bool(value)) => ArgumentValue::Bool(*value),
            (TypeKind::Number, Value::Number(value)) => ArgumentValue::Number(value.get()),
            (TypeKind::Text, Value::Text(value)) => ArgumentValue::Text(value.clone()),
            (TypeKind::Duration, Value::Duration(value)) => ArgumentValue::Duration(*value),
            (TypeKind::Moment, Value::Moment(value)) => ArgumentValue::Moment(*value),
            (TypeKind::Enum { .. }, Value::Text(word)) if t.fits(value, ty) => ArgumentValue::Enum(word.clone()),
            (TypeKind::Shape { .. }, Value::Record(held)) => {
                let fields = t.fields_of(ty)?;
                if fields.len() != held.len() {
                    return None;
                }
                for (field, value) in fields.iter().zip(held).rev() {
                    pending.push((t.string(field.name)?, field.ty, value));
                }
                ArgumentValue::Shape(held.len())
            }
            (TypeKind::Map { key, value: of }, Value::Record(held)) => {
                let keys = t.map_keys(*key)?;
                if keys.len() != held.len() {
                    return None;
                }
                for (key, value) in keys.into_iter().zip(held).rev() {
                    pending.push((key, *of, value));
                }
                ArgumentValue::Shape(held.len())
            }
            (TypeKind::List(item), Value::List(items)) => {
                for value in items.iter().rev() {
                    pending.push(("", *item, value));
                }
                ArgumentValue::List(items.len())
            }
            (TypeKind::TaggedEnum { .. }, Value::Record(held)) => {
                let Some(Value::Text(tag)) = held.first() else {
                    return None;
                };
                let (_, variant) = t.find_variant(ty, tag)?;
                let fields = t.variant_fields_range(variant.fields)?;
                if fields.len().checked_add(1) != Some(held.len()) {
                    return None;
                }
                for (field, value) in fields.iter().zip(held.iter().skip(1)).rev() {
                    let fname = t.string(field.name)?;
                    if fname == "case" {
                        return None;
                    }
                    pending.push((fname, field.ty, value));
                }
                nodes.push(Argument {
                    name: name.to_owned(),
                    value: ArgumentValue::Shape(held.len()),
                });
                nodes.push(Argument {
                    name: "case".to_owned(),
                    value: ArgumentValue::Text(tag.clone()),
                });
                continue;
            }
            _ => return None,
        };
        nodes.push(Argument { name: name.to_owned(), value: node });
    }
    Some(nodes)
}

/// Why a session could not carry an effect.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Uncarried {
    /// A row of the plan the effect names is missing, which the loader
    /// refuses.
    Plan,
    /// A write the compiled records have no address for, or of a kind they
    /// do not carry yet.
    Scene(nux_scene_driver::Uncarried),
}

/// The engine operations each presented instance's driver has yet to
/// apply, by instance, in the machine's order.
pub(crate) type Held = CompactMap<u64, Vec<Operation>>;

/// Each effect as rows, in order, its `scene` writes held as engine
/// operations for the instance's driver: all of them, or the rows before
/// the first write that cannot be carried and why it cannot. `presented` is
/// the record's stack after the step, which names each `scene` effect's
/// instance; `before` is the stack as the step began, which names the
/// instance of one for an instance that left in the step. A `scene`
/// effect's batch is held whole or not at all.
pub(crate) fn carry(
    plan: &Plan,
    surface_order: (
        &mut u64,
        &mut CompactMap<u64, Vec<u64>>,
        &View,
        &CompactMap<u64, crate::adopt::IdRemap>,
    ),
    held: &mut Held,
    before: &[OnStack],
    presented: &[OnStack],
    effects: &[Effect],
) -> Result<Vec<Row>, (Vec<Row>, Uncarried)> {
    let (seq, held_seq, view, id_remaps) = surface_order;
    let mut rows = Vec::with_capacity(effects.len());
    for effect in effects {
        let carried = match effect {
            Effect::Scene { instance, writes } => {
                let stack = if presented.iter().any(|one| one.instance == *instance) { presented } else { before };
                let overlay_z = crate::session::overlay_row_z(plan.tables(), stack, *instance);
                let (existing_boxes, existing_styles) = if overlay_z.is_some() {
                    crate::session::overlay_root_ids_in_engine_space(plan, stack, view, id_remaps, *instance)
                } else {
                    (Vec::new(), Vec::new())
                };
                surface_row_operations_with_roots(writes, overlay_z, &existing_boxes, &existing_styles)
                    .map(|carried| {
                        let count = carried.len();
                        if let Some(list) = held.get_or_default(instance.0) {
                            list.extend(carried);
                        }
                        if let Some(seqs) = held_seq.get_or_default(instance.0) {
                            for _ in 0..count {
                                *seq = seq.saturating_add(1);
                                seqs.push(*seq);
                            }
                        }
                    })
                    .map_err(Uncarried::Scene)
            }
            other => row(plan, other).map(|row| rows.push(row)),
        };
        if let Err(why) = carried {
            return Err((rows, why));
        }
    }
    Ok(rows)
}

/// An effect other than `scene` as its one row.
fn row(plan: &Plan, effect: &Effect) -> Result<Row, Uncarried> {
    let t = plan.tables();
    Ok(match effect {
        Effect::Present {
            route,
            instance,
            presentation,
        } => {
            // In a plan with a router, the route is a row of its own table.
            let name = if t.router.is_some() {
                t.stack_routes.get(route.index()).map(|row| row.name)
            } else {
                t.routes.get(route.index()).map(|row| row.name)
            };
            let name = name.and_then(|name| t.string(name)).ok_or(Uncarried::Plan)?;
            Row::Present {
                route: name.to_owned(),
                instance: instance.0,
                presentation: *presentation,
            }
        }
        Effect::Pop { instance } => Row::Pop { instance: instance.0 },
        Effect::Dismiss { reason } => Row::Dismiss { reason: reason.clone() },
        Effect::End { reason } => Row::End { reason: reason.clone() },
        Effect::Note { kind, .. } => Row::Note { kind: *kind },
        Effect::Call {
            id,
            ext,
            place,
            arguments: values,
            awaited,
        } => {
            let row = t.externs.get(ext.index()).ok_or(Uncarried::Plan)?;
            let name = t.string(row.name).ok_or(Uncarried::Plan)?;
            let library = match row.by {
                AnsweredBy::Library(path) => Some(t.string(path).ok_or(Uncarried::Plan)?.to_owned()),
                AnsweredBy::App | AnsweredBy::Steps | AnsweredBy::Function { .. } => None,
            };
            Row::Call {
                id: *id,
                extern_id: *ext,
                ext: name.to_owned(),
                library,
                awaited: *awaited,
                place: *place,
                arguments: arguments(t, row.params, values).ok_or(Uncarried::Plan)?,
            }
        }
        Effect::WakeAt { at } => Row::WakeAt { at: at.map(|at| at.0) },
        Effect::HandOver => Row::HandOver,
        Effect::Save { slots, .. } => Row::Save {
            values: saved(t, slots).ok_or(Uncarried::Plan)?,
        },
        Effect::OpenWebSurface {
            route,
            params,
            query,
            persisted_state,
        } => {
            let name = t
                .stack_routes
                .get(route.index())
                .and_then(|row| t.string(row.name))
                .ok_or(Uncarried::Plan)?;
            Row::OpenWebSurface {
                route: name.to_owned(),
                params: params.clone(),
                query: query.clone(),
                persisted_state: saved(t, persisted_state).ok_or(Uncarried::Plan)?,
            }
        }
        Effect::Haptic { preset, intensity } => Row::Haptic {
            preset: preset.as_str().to_owned(),
            intensity: *intensity,
        },
        Effect::Scene { .. } => return Err(Uncarried::Plan),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::arithmetic_side_effects)]

    use primer_compile::{Header, compile_with_scene};
    use nux_machine::{Effect, Ending, FaultCode, Instance};
    use primer_plan::compact_map::CompactMap;
    use primer_plan::{SlotId, Value};

    use super::{Argument, ArgumentValue, Held, Row, carry};

    const SOURCE: &str = "routes nav\n  main \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"main\"))\n  view\n    for e in stack(nav) key=e.id\n      Main  presentation=\"sheet\" swipe=none\n\ncomponent Main\n  view\n    text \"Hello\" id=\"label\"\n";

    const SHOWN: Instance = Instance(3);

    #[test]
    fn every_other_effect_is_one_row() {
        let (plan, _, _scene) =
            compile_with_scene(&[("app.pr", SOURCE)], "app", &Header { app: "app", experience: "rows", version: 1 }).unwrap_or_else(|refused| panic!("{refused:#?}"));
        let effects = vec![
            Effect::Pop { instance: SHOWN },
            Effect::Dismiss { reason: Some("done".to_owned()) },
            Effect::End {
                reason: Ending::Fault(FaultCode::ActionCheck),
            },
            Effect::HandOver,
        ];
        let mut held = Held::new();
        let mut seq = 0u64;
        let mut held_seq = CompactMap::new();
        let view = nux_machine::View::default();
        let remaps = CompactMap::new();
        let rows = carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut held, &[], &[], &effects).expect("carried");
        assert_eq!(
            rows,
            vec![
                Row::Pop { instance: 3 },
                Row::Dismiss {
                    reason: Some("done".to_owned())
                },
                Row::End {
                    reason: Ending::Fault(FaultCode::ActionCheck)
                },
                Row::HandOver,
            ]
        );
        assert!(held.is_empty());
    }

    /// A moment, a map and a duration a call is made with are nodes of
    /// their own: the moment and the duration in whole milliseconds, the
    /// map as a shape named by its parameter with a node for each key of
    /// its enum, in the order the map holds them, the text order of its
    /// keys (`large` before `small`), named by the key. A call's moment and
    /// map come only from what a host's resources say, so the call is made
    /// here by hand, as the machine makes it, with the values in the order
    /// of the declaration's parameters.
    ///
    /// Oracle: the declaration line `send client remind(at: moment, prices:
    /// map(enum<"small", "large">, number), wait: duration): Lamp`, with
    /// the values handed in.
    #[test]
    fn a_moment_and_a_map_are_said_as_they_are_declared() {
        use nux_machine::{Id, RecordId};
        use primer_plan::{ExternId, Number, Place};

        use super::{Argument, ArgumentValue};

        // A send nobody makes is no row of the plan, so `begin` makes it.
        const REMINDS: &str = "routes nav\n  main \"/\"\n\nevent client started()\n\nshape Lamp\n  lamp: number\nresource when: moment  needs client\nresource price_of: map(enum<\"small\", \"large\">, number)  needs client\nsend remind(at: moment, prices: map(enum<\"small\", \"large\">, number), wait: duration): Lamp  needs client\n\ncomponent App\n  mutation reminded: Lamp  then took\n  on started\n    begin\n  action begin\n    send reminded = remind(at=when, prices=price_of, wait=6h)\n  action took\n    nav = push(nav, path(\"main\"))\n  view\n    for e in stack(nav) key=e.id\n      Main  presentation=\"sheet\" swipe=none\n\ncomponent Main\n  view\n    text \"Hello\" id=\"label\"\n";
        let (plan, _, _scene) =
            compile_with_scene(&[("app.pr", REMINDS)], "app",&Header { app: "app", experience: "rows", version: 1 }).unwrap_or_else(|refused| panic!("{refused:#?}"));
        let t = plan.tables();
        let ext = t.externs.iter().position(|row| t.string(row.name) == Some("remind")).expect("`remind` is a row of the plan");
        let number = |value: f64| Value::Number(Number::new(value).unwrap());
        // 2026-12-02T18:00:00Z, small 4.99 and large 39.99, and 6h.
        let effects = vec![Effect::Call {
            id: Id { record: RecordId(1), generation: 1, counter: 0 },
            ext: ExternId(u32::try_from(ext).unwrap()),
            place: Place::Client,
            arguments: vec![Value::Moment(1_796_234_400_000), Value::Record(vec![number(39.99), number(4.99)]), Value::Duration(21_600_000)],
            awaited: true,
        }];
        let mut seq = 0u64;
        let mut held_seq = CompactMap::new();
        let view = nux_machine::View::default();
        let remaps = CompactMap::new();
        let rows = carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut Held::new(), &[], &[], &effects).expect("carried");
        let node = |name: &str, value| Argument { name: name.to_owned(), value };
        assert_eq!(
            rows,
            vec![Row::Call {
                id: Id { record: RecordId(1), generation: 1, counter: 0 },
                extern_id: ExternId(u32::try_from(ext).unwrap()),
                ext: "remind".to_owned(),
                library: None,
                awaited: true,
                place: Place::Client,
                arguments: vec![
                    node("at", ArgumentValue::Moment(1_796_234_400_000)),
                    node("prices", ArgumentValue::Shape(2)),
                    node("large", ArgumentValue::Number(39.99)),
                    node("small", ArgumentValue::Number(4.99)),
                    node("wait", ArgumentValue::Duration(21_600_000)),
                ],
            }]
        );
        // A map short of a key of its enum is not of its type: no row.
        let short = vec![Effect::Call {
            id: Id { record: RecordId(1), generation: 1, counter: 1 },
            ext: ExternId(u32::try_from(ext).unwrap()),
            place: Place::Client,
            arguments: vec![Value::Moment(0), Value::Record(vec![number(4.99)]), Value::Duration(0)],
            awaited: true,
        }];
        assert!(carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut Held::new(), &[], &[], &short).is_err());
    }

    /// A plan with two slots marked `persist`: an enum and a text.
    const SAVES: &str = "routes nav\n  main \"/\"\n\nevent client started()\n\ncomponent App\n  state mood: enum<\"calm\", \"sleep\"> = \"calm\"  persist\n  state note = \"\"  persist\n  on started\n    begin\n  action begin\n    mood = \"sleep\"\n    note = \"late\"\n    nav = push(nav, path(\"main\"))\n  view\n    for e in stack(nav) key=e.id\n      Main  presentation=\"sheet\" swipe=none\n\ncomponent Main\n  view\n    text \"Hello\" id=\"label\"\n";

    /// A save is one row, in its place among the others, each slot it
    /// carries a node at the top named by the slot and read as the slot's
    /// type: the enum by its word, as the source writes it. It
    /// stops nothing after it.
    #[test]
    fn a_save_is_one_row_of_its_slots_by_name() {
        let (plan, _, _scene) =
            compile_with_scene(&[("app.pr", SAVES)], "app", &Header { app: "app", experience: "rows", version: 1 }).unwrap_or_else(|refused| panic!("{refused:#?}"));
        let t = plan.tables();
        let slot = |name: &str| SlotId(t.slots.iter().position(|row| t.string(row.name) == Some(name)).unwrap() as u32);
        let effects = vec![
            Effect::Pop { instance: SHOWN },
            Effect::Save {
                generation: 2,
                slots: vec![(slot("mood"), Value::text("sleep")), (slot("note"), Value::Text("late".to_owned()))],
            },
            Effect::HandOver,
        ];
        let mut held = Held::new();
        let mut seq = 0u64;
        let mut held_seq = CompactMap::new();
        let view = nux_machine::View::default();
        let remaps = CompactMap::new();
        let rows = carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut held, &[], &[], &effects).expect("carried");
        let values = vec![
            Argument {
                name: "mood".to_owned(),
                value: ArgumentValue::Enum("sleep".to_owned()),
            },
            Argument {
                name: "note".to_owned(),
                value: ArgumentValue::Text("late".to_owned()),
            },
        ];
        assert_eq!(rows, vec![Row::Pop { instance: 3 }, Row::Save { values }, Row::HandOver]);
        assert!(held.is_empty());
        // A value not of its slot's type is no row the session can carry.
        let wrong = vec![Effect::Save {
            generation: 2,
            slots: vec![(slot("note"), Value::Bool(true))],
        }];
        assert!(carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut Held::new(), &[], &[], &wrong).is_err());
        // A word that is none of the enum's is not carried.
        let dusk = vec![Effect::Save { generation: 2, slots: vec![(slot("mood"), Value::text("dusk"))] }];
        assert!(carry(&plan, (&mut seq, &mut held_seq, &view, &remaps), &mut Held::new(), &[], &[], &dusk).is_err());
    }
}
