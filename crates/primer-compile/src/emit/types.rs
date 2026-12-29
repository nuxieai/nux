//! Types, the empty value of each, and turning a value of one type into
//! one of another where the checker lets the first stand for the second.

use std::collections::BTreeMap;

use primer_plan::limits::{MAX_VALUE_DEPTH, MAX_VALUE_SIZE};
use primer_plan::{FieldId, Instr, Number, TypeId, TypeKind, Value};

use super::code::{Code, Past};
use super::{Emit, Gen, Stop};
use crate::checked::{EnumId, Key, ShapeId, TaggedEnumId, Ty};
use crate::syntax::{Duration, Unit};

/// A type the builder holds once, however often it is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shared {
    Number,
    Boolean,
    Text,
    Duration,
    Moment,
    List(u32),
    Optional(u32),
    Map(u32, u32),
}

/// The types made so far: each shared kind, written list of an enum's
/// values and shape once, and how
/// many rows the builder's type table holds, which is what each of its
/// searches of that table costs.
#[derive(Debug, Default)]
pub(super) struct Types {
    shared: BTreeMap<Shared, TypeId>,
    enums: Vec<Option<TypeId>>,
    pub(super) shapes: Vec<Option<TypeId>>,
    pub(super) tagged_enums: Vec<Option<TypeId>>,
    /// Shapes and tagged enums being made, so a loop among them (which the checker
    /// refuses) is found instead of followed.
    making_shapes: Vec<bool>,
    making_enums: Vec<bool>,
    pub(super) rows: usize,
    /// For each shape made with a rule on a field, its first field's row:
    /// what `problem` names a field by.
    ruled: BTreeMap<usize, FieldId>,
}

impl Types {
    pub(super) fn new(enums: usize, shapes: usize, tagged_enums: usize) -> Self {
        Self {
            shared: BTreeMap::new(),
            enums: vec![None; enums],   // unmetered: one for each written list of an enum's values, charged by the caller
            shapes: vec![None; shapes], // unmetered: one for each shape declared, charged by the caller
            tagged_enums: vec![None; tagged_enums], // unmetered: one for each tagged enum declared, charged by the caller
            making_shapes: vec![false; shapes], // unmetered: one for each shape declared, charged by the caller
            making_enums: vec![false; tagged_enums], // unmetered: one for each tagged enum declared, charged by the caller
            rows: 0,
            ruled: BTreeMap::new(),
        }
    }
}

/// The milliseconds a length of time written in source is.
pub(super) fn millis(duration: &Duration) -> i64 {
    let unit: i64 = match duration.unit {
        Unit::Milliseconds => 1,
        Unit::Seconds => 1_000,
        Unit::Minutes => 60_000,
        Unit::Hours => 3_600_000,
        Unit::Days => 86_400_000,
    };
    i64::from(duration.count).saturating_mul(unit)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nominal {
    Shape(ShapeId),
    TaggedEnum(TaggedEnumId),
}

/// The nominal type (`Shape` or `TaggedEnum`) a type reaches through lists,
/// optionals and map values, if any: at most one, as each level of a type
/// holds at most one other.
fn nominal_in(ty: &Ty) -> Option<Nominal> {
    match ty {
        Ty::Shape(shape) => Some(Nominal::Shape(*shape)),
        Ty::TaggedEnum(enum_id) => Some(Nominal::TaggedEnum(*enum_id)),
        Ty::List(inner) | Ty::Optional(inner) => nominal_in(inner),
        Ty::Map { value, .. } => nominal_in(value),
        _ => None,
    }
}

impl Emit<'_> {
    /// The plan's type for a core type, made the first time it is needed.
    /// Every other type is a fault: the checker gives a declaration or a
    /// value nothing else.
    pub(super) fn ty(&mut self, ty: &Ty) -> Result<TypeId, Stop> {
        self.meter.charge(1);
        let shared = match ty {
            Ty::Number => Shared::Number,
            Ty::Boolean => Shared::Boolean,
            Ty::Text => Shared::Text,
            Ty::Duration => Shared::Duration,
            Ty::Moment => Shared::Moment,
            Ty::Enum(enumeration) => return self.enum_type(*enumeration),
            Ty::Shape(shape) => return self.shape_type(*shape),
            Ty::TaggedEnum(enum_id) => return self.tagged_enum_type(*enum_id),
            Ty::List(inner) => Shared::List(self.ty(inner)?.0),
            Ty::Optional(inner) => Shared::Optional(self.ty(inner)?.0),
            Ty::Map { key: Key::Enum(key), value } => {
                let key = self.enum_type(*key)?;
                Shared::Map(key.0, self.ty(value)?.0)
            }
            // A router and an entry, as the builder declares them; an
            // entry's `params` is the entry.
            Ty::Router => return Ok(self.b.router_types().0),
            Ty::Entry | Ty::Params => return Ok(self.b.router_types().1),
            // A location, as the builder declares it, which the router's
            // row names.
            Ty::Place => return Ok(self.b.location_type()),
            Ty::Action(_)
            | Ty::Stated
            | Ty::Refused => {
                return Err(self.fault(&format!("a value of the type {ty:?} has no type in the plan")));
            }
        };
        if let Some(id) = self.types.shared.get(&shared) {
            return Ok(*id);
        }
        // The builder looks a shared kind up in its whole type table.
        self.meter.charge(self.types.rows);
        let kind = match shared {
            Shared::Number => TypeKind::Number,
            Shared::Boolean => TypeKind::Boolean,
            Shared::Text => TypeKind::Text,
            Shared::Duration => TypeKind::Duration,
            Shared::Moment => TypeKind::Moment,
            Shared::List(item) => TypeKind::List(TypeId(item)),
            Shared::Optional(item) => TypeKind::Optional(TypeId(item)),
            Shared::Map(key, value) => TypeKind::Map { key: TypeId(key), value: TypeId(value) },
        };
        let id = self.b.ty(kind);
        self.types.rows = self.types.rows.saturating_add(1);
        self.types.shared.insert(shared, id);
        Ok(id)
    }

    /// The plan's type of an enum: one for each list of its values the
    /// program writes, its values in the order written, so the first is
    /// the empty value of the places that write that list. A value is held
    /// as its word, which every list of the same values holds.
    fn enum_type(&mut self, enumeration: EnumId) -> Result<TypeId, Stop> {
        if let Some(Some(id)) = self.types.enums.get(enumeration.written) {
            return Ok(*id);
        }
        let program = self.program;
        let Some(declared) = program.enums.get(enumeration.written) else {
            return Err(self.fault("an enum the program does not declare"));
        };
        let names: Vec<&str> = self.m().each(&declared.values).map(String::as_str).collect();
        self.names(&names);
        let id = self.b.enumeration(&names);
        self.types.rows = self.types.rows.saturating_add(1);
        if let Some(slot) = self.types.enums.get_mut(enumeration.written) {
            *slot = Some(id);
        }
        Ok(id)
    }

    /// A shape's type, after the type of every nominal type (`Shape` or
    /// `TaggedEnum`) its fields reach.
    pub(super) fn shape_type(&mut self, shape: ShapeId) -> Result<TypeId, Stop> {
        self.nominal_type(Nominal::Shape(shape))
    }

    /// A tagged enum's type, after the type of every nominal type its
    /// variant payload fields reach.
    pub(super) fn tagged_enum_type(&mut self, enum_id: TaggedEnumId) -> Result<TypeId, Stop> {
        self.nominal_type(Nominal::TaggedEnum(enum_id))
    }

    /// Iterative bottom-up emission over the unified `Shape ∪ TaggedEnum`
    /// dependency graph (never recursive).
    fn nominal_type(&mut self, root: Nominal) -> Result<TypeId, Stop> {
        let program = self.program;
        // Stack frame: `(node, field_cursor)` where for `TaggedEnum` the
        // cursor flattens across `(variant, field)`.
        let mut stack: Vec<(Nominal, usize, usize)> = vec![(root, 0, 0)];
        while let Some(&(at, cursor_a, cursor_b)) = stack.last() {
            self.meter.charge(1);
            if self.meter.out() {
                return Err(Stop);
            }
            match at {
                Nominal::Shape(shape) => {
                    if let Some(Some(id)) = self.types.shapes.get(shape.0) {
                        let id = *id;
                        stack.pop();
                        if stack.is_empty() {
                            return Ok(id);
                        }
                        continue;
                    }
                    let Some(declared) = program.shapes.get(shape.0) else {
                        return Err(self.fault("a shape the program does not declare"));
                    };
                    if let Some(making) = self.types.making_shapes.get_mut(shape.0) {
                        *making = true;
                    }
                    if let Some(field) = declared.fields.get(cursor_a) {
                        if let Some(top) = stack.last_mut() {
                            top.1 = cursor_a.saturating_add(1);
                        }
                        if let Some(inner) = nominal_in(&field.ty) {
                            let (made, making) = match inner {
                                Nominal::Shape(s) => (
                                    self.types.shapes.get(s.0).is_some_and(Option::is_some),
                                    self.types.making_shapes.get(s.0).copied().unwrap_or(false),
                                ),
                                Nominal::TaggedEnum(e) => (
                                    self.types.tagged_enums.get(e.0).is_some_and(Option::is_some),
                                    self.types.making_enums.get(e.0).copied().unwrap_or(false),
                                ),
                            };
                            if !made {
                                if making {
                                    return Err(self.fault("a shape that holds itself"));
                                }
                                stack.push((inner, 0, 0));
                            }
                        }
                        continue;
                    }
                    let declared_fields = self.shape_fields_for(shape, &declared.fields);
                    let mut fields: Vec<(&str, TypeId, Option<&str>)> = Vec::new();
                    for field in self.m().each(declared_fields) {
                        let ty = self.ty(&field.ty)?;
                        fields.push((field.name.text.as_str(), ty, field.label.as_deref()));
                    }
                    let names: Vec<&str> = self.m().each(&fields).map(|(name, _, _)| *name).collect();
                    self.names(&names);
                    if let Some(label) = declared.label.as_deref() {
                        self.names(&[label]);
                    }
                    for (_, _, label) in self.m().each(&fields) {
                        if let Some(label) = label {
                            self.names(&[*label]);
                        }
                    }
                    let id = self.b.shape_labelled(declared.label.as_deref(), &fields);
                    self.types.rows = self.types.rows.saturating_add(1);
                    self.shape_rules(shape, id);
                    if let Some(slot) = self.types.shapes.get_mut(shape.0) {
                        *slot = Some(id);
                    }
                }
                Nominal::TaggedEnum(enum_id) => {
                    if let Some(Some(id)) = self.types.tagged_enums.get(enum_id.0) {
                        let id = *id;
                        stack.pop();
                        if stack.is_empty() {
                            return Ok(id);
                        }
                        continue;
                    }
                    let Some(declared) = program.tagged_enums.get(enum_id.0) else {
                        return Err(self.fault("a tagged enum the program does not declare"));
                    };
                    if let Some(making) = self.types.making_enums.get_mut(enum_id.0) {
                        *making = true;
                    }
                    if let Some(variant) = declared.variants.get(cursor_a) {
                        if let Some(field) = variant.fields.get(cursor_b) {
                            if let Some(top) = stack.last_mut() {
                                top.2 = cursor_b.saturating_add(1);
                            }
                            if let Some(inner) = nominal_in(&field.ty) {
                                let (made, making) = match inner {
                                    Nominal::Shape(s) => (
                                        self.types.shapes.get(s.0).is_some_and(Option::is_some),
                                        self.types.making_shapes.get(s.0).copied().unwrap_or(false),
                                    ),
                                    Nominal::TaggedEnum(e) => (
                                        self.types.tagged_enums.get(e.0).is_some_and(Option::is_some),
                                        self.types.making_enums.get(e.0).copied().unwrap_or(false),
                                    ),
                                };
                                if !made {
                                    if making {
                                        return Err(self.fault("a tagged enum that holds itself"));
                                    }
                                    stack.push((inner, 0, 0));
                                }
                            }
                            continue;
                        }
                        if let Some(top) = stack.last_mut() {
                            top.1 = cursor_a.saturating_add(1);
                            top.2 = 0;
                        }
                        continue;
                    }
                    // Every nominal type reached by variant payloads is made.
                    let mut variants_owned: Vec<(&str, Vec<(&str, TypeId)>)> = Vec::new();
                    let mut all_names: Vec<&str> = Vec::new();
                    for variant in self.m().each(&declared.variants) {
                        all_names.push(variant.name.text.as_str());
                        let mut vfields: Vec<(&str, TypeId)> = Vec::new();
                        for field in self.m().each(&variant.fields) {
                            all_names.push(field.name.text.as_str());
                            let fty = self.ty(&field.ty)?;
                            vfields.push((field.name.text.as_str(), fty));
                        }
                        variants_owned.push((variant.name.text.as_str(), vfields));
                    }
                    self.names(&all_names);
                    let variants_ref: Vec<(&str, &[(&str, TypeId)])> = self
                        .m()
                        .each(&variants_owned)
                        .map(|(name, fields)| (*name, fields.as_slice()))
                        .collect();
                    let id = self.b.tagged_enum(&variants_ref);
                    self.types.rows = self.types.rows.saturating_add(1);
                    if let Some(slot) = self.types.tagged_enums.get_mut(enum_id.0) {
                        *slot = Some(id);
                    }
                }
            }
        }
        Err(self.fault("a nominal type with no plan type"))
    }

    /// The rules after a shape's fields' types, written into the plan's
    /// `rules` table as the shape is made. A shape with none writes
    /// nothing and spends nothing.
    fn shape_rules(&mut self, shape: ShapeId, id: TypeId) {
        let Some(declared) = self.program.shapes.get(shape.0) else { return };
        // unmetered: the shape's fields, charged as its type was made
        if declared.fields.iter().all(|field| field.rules.is_empty()) {
            return;
        }
        let Some(first) = declared.fields.first() else { return };
        // Each search of the builder walks its field rows up to the one
        // it finds: the shape's fields were the last made, so at most
        // the rows before them and the shape's own.
        let start = self.b.field_of(id, &first.name.text);
        let searched = usize::try_from(start.0).unwrap_or(usize::MAX).saturating_add(declared.fields.len());
        self.meter.charge(searched);
        self.types.ruled.insert(shape.0, start);
        for field in self.m().each(&declared.fields) {
            for rule in self.m().each(&field.rules) {
                self.meter.charge(searched);
                self.b.rule(id, &field.name.text, rule.kind);
            }
        }
    }

    /// The row of a field of a shape with rules, by its position.
    pub(super) fn ruled_field(&mut self, shape: ShapeId, index: usize) -> Result<FieldId, Stop> {
        self.shape_type(shape)?;
        let start = self.types.ruled.get(&shape.0).copied().ok_or_else(|| self.fault("a field with a rule on a shape with none"))?;
        let index = u32::try_from(index).map_err(|_| self.fault("a field past the plan's rows"))?;
        Ok(FieldId(start.0.saturating_add(index)))
    }

    /// A shape the builder makes for a row's values (an action's
    /// parameters, a send's parameters): counted, as it adds a type.
    pub(super) fn shape_row_made(&mut self) {
        self.types.rows = self.types.rows.saturating_add(1);
    }

    /// Each field's type of a list of declared fields, in order.
    pub(super) fn field_types<'f>(&mut self, fields: impl IntoIterator<Item = (&'f str, &'f Ty)>) -> Result<Vec<(&'f str, TypeId)>, Stop> {
        let mut out = Vec::new();
        for (name, ty) in self.m().each(fields) {
            out.push((name, self.ty(ty)?));
        }
        Ok(out)
    }

    /// The value a type holds before anything is known of it: `false`, 0,
    /// empty text, `none`, an empty list, a record of empty fields, and for
    /// a map a record of the empty value for each of its keys. This is the
    /// value a plain read of a resource gives before it is ready, as
    /// decided for the language, and a fact the host has not yet handed in.
    ///
    /// PROVISIONAL, UNIV-6445: no document gives an enum or a moment an
    /// empty value. An enum's is the word of the first value written at
    /// the place that holds it, which the type carries; a moment's is the
    /// moment 0.
    pub(super) fn empty_value(&mut self, ty: &Ty) -> Result<Value, Stop> {
        let mut size: u32 = 0;
        self.empty_within(ty, 0, &mut size)
    }

    fn empty_within(&mut self, ty: &Ty, depth: u32, size: &mut u32) -> Result<Value, Stop> {
        self.meter.charge(1);
        *size = size.saturating_add(1);
        // A guard: the checker refuses every type whose deepest value is
        // more than `MAX_VALUE_DEPTH` levels deep (`limit.type_nesting`),
        // and an empty value is never deeper than its type's deepest, so
        // no checked type reaches it for its depth. Its size is not the
        // checker's rule, and does.
        if depth > MAX_VALUE_DEPTH || *size > MAX_VALUE_SIZE {
            let message = format!(
                "the empty value of this type is larger than a value may be: a value is at most {MAX_VALUE_DEPTH} levels deep and {MAX_VALUE_SIZE} parts"
            );
            return Err(self.too_large(crate::refusals::LIMIT_PLAN, &message));
        }
        let depth = depth.saturating_add(1);
        Ok(match ty {
            Ty::Number => Value::Number(Number::ZERO),
            Ty::Boolean => Value::Bool(false),
            Ty::Text => Value::text(""),
            Ty::Duration => Value::Duration(0),
            Ty::Moment => Value::Moment(0),
            Ty::Optional(_) => Value::None,
            Ty::List(_) => Value::List(Vec::new()),
            Ty::Enum(enumeration) => {
                let program = self.program;
                let Some(first) = program.written(*enumeration).first() else {
                    return Err(self.fault("an enum with no values"));
                };
                // A word is a text: one part for each of its bytes.
                self.meter.charge(first.len());
                *size = size.saturating_add(u32::try_from(first.len()).unwrap_or(u32::MAX));
                if *size > MAX_VALUE_SIZE {
                    let message = format!("the empty value of this type is larger than a value may be: a value is at most {MAX_VALUE_SIZE} parts");
                    return Err(self.too_large(crate::refusals::LIMIT_PLAN, &message));
                }
                Value::text(first.as_str())
            }
            Ty::Shape(shape) => {
                let program = self.program;
                let Some(declared) = program.shapes.get(shape.0) else {
                    return Err(self.fault("a shape the program does not declare"));
                };
                let declared_fields = self.shape_fields_for(*shape, &declared.fields);
                let mut fields = Vec::new();
                for field in self.m().each(declared_fields) {
                    fields.push(self.empty_within(&field.ty, depth, size)?);
                }
                Value::Record(fields)
            }
            Ty::TaggedEnum(enum_id) => {
                let program = self.program;
                let Some(declared) = program.tagged_enums.get(enum_id.0) else {
                    return Err(self.fault("a tagged enum the program does not declare"));
                };
                let Some(first) = declared.variants.first() else {
                    return Err(self.fault("a tagged enum with no cases"));
                };
                let tag = first.name.text.as_str();
                self.meter.charge(tag.len());
                *size = size.saturating_add(1).saturating_add(u32::try_from(tag.len()).unwrap_or(u32::MAX));
                if *size > MAX_VALUE_SIZE {
                    let message = format!("the empty value of this type is larger than a value may be: a value is at most {MAX_VALUE_SIZE} parts");
                    return Err(self.too_large(crate::refusals::LIMIT_PLAN, &message));
                }
                let cap = first.fields.len().saturating_add(1);
                self.meter.charge(cap);
                let mut items = Vec::with_capacity(cap); // unmetered: charged above
                items.push(Value::text(tag));
                for field in self.m().each(&first.fields) {
                    items.push(self.empty_within(&field.ty, depth, size)?);
                }
                Value::Record(items)
            }
            Ty::Map { key: Key::Enum(key), value } => {
                let count = self.program.members(*key).len();
                let mut fields = Vec::new();
                for _ in self.m().each(0..count) {
                    fields.push(self.empty_within(value, depth, size)?);
                }
                Value::Record(fields)
            }
            Ty::Action(_)
            | Ty::Router
            | Ty::Place
            | Ty::Entry
            | Ty::Params
            | Ty::Stated
            | Ty::Refused => {
                return Err(self.fault(&format!("a value of the type {ty:?} has no empty value")));
            }
        })
    }

    /// How a value of type `have` becomes one of type `want`, where the
    /// checker lets the one stand for the other: a value for its optional,
    /// and a list or a map of values for one of their optionals, however
    /// deep. Equal types need nothing. The one rule each value handed to a
    /// place of another type follows: the program's code ([`Self::convert`]),
    /// a constant ([`Self::convert_value`]), and what a test's host answers
    /// before a step compares it with what a call was handed.
    pub(super) fn conversion(&mut self, have: &Ty, want: &Ty) -> Result<Conversion, Stop> {
        self.meter.charge(1);
        if have == want {
            return Ok(Conversion::Same);
        }
        // A value whose parts are each the same value still is so whole.
        let within = |inner: Conversion, wrap: fn(Box<Conversion>) -> Conversion| match inner {
            Conversion::Retyped => Conversion::Retyped,
            inner => wrap(Box::new(inner)),
        };
        Ok(match (have, want) {
            (Ty::Optional(have), Ty::Optional(want)) => within(self.conversion(have, want)?, Conversion::Within),
            (have, Ty::Optional(want)) => Conversion::Held(Box::new(self.conversion(have, want)?)),
            (Ty::List(have), Ty::List(want)) => within(self.conversion(have, want)?, Conversion::Items),
            (Ty::Map { key, value: have }, Ty::Map { key: other, value: want }) if key == other => within(self.conversion(have, want)?, Conversion::Values),
            // An enum's value is held as its word: as a text, and as the
            // same value of an enum that holds each of its values, it is
            // that word still. Two lists of one set are one type, `Same`
            // above; otherwise each value is looked up once in the wider
            // set's index, charged its text, as the checker did when it
            // let the value stand there.
            (Ty::Enum(_), Ty::Text) => Conversion::Retyped,
            (Ty::Enum(of), Ty::Enum(to)) => {
                let program = self.program;
                for member in self.m().each(program.members(*of)) {
                    self.meter.charge(member.len());
                    if !program.holds_value(*to, member) {
                        return Err(self.fault(&format!("a value of the type {have:?} stands where a {want:?} is needed, and it is not one of its values")));
                    }
                }
                Conversion::Retyped
            }
            _ => return Err(self.fault(&format!("a value of the type {have:?} stands where a {want:?} is needed"))),
        })
    }

    /// Writes, for the enum value on the stack, of the enum `of`, what
    /// `each` writes for its position: each value but the last tested in
    /// order against the one held, by its word, the last taken without a
    /// test, as a `match` takes its last case ([`Self::dispatch`]): what
    /// `<` and the other orderings compare an enum's value by, its rank in
    /// text order.
    pub(super) fn by_value(&mut self, code: &mut Code<'_>, of: EnumId, mut each: impl FnMut(&mut Self, &mut Code<'_>, usize) -> Gen) -> Gen {
        let count = self.program.members(of).len();
        let Some(last) = count.checked_sub(1) else {
            return Err(self.fault("an enum with no values"));
        };
        let held = self.within(code.local())?;
        code.i(Instr::SetLocal(held));
        let end = code.label();
        for index in self.m().each(0..last) {
            let next = code.label();
            code.i(Instr::Local(held));
            if !code.member(of, index) {
                return Err(self.fault("an enum value past its values"));
            }
            code.i(Instr::Equal);
            code.jump_if_false(next);
            each(self, code, index)?;
            code.jump(end);
            code.place(next);
        }
        each(self, code, last)?;
        code.place(end);
        Ok(())
    }

    /// Each value of the enum `of` by its rank in text order, the order of
    /// their UTF-16 code units, as numbers: what `<` and the other
    /// orderings compare two of its values by.
    pub(super) fn ranks(&self, of: EnumId) -> Vec<f64> {
        self.m().each(self.text_order(of)).map(|rank| rank as f64).collect()
    }

    /// The rank of each value of the enum `of` in text order
    /// ([`primer_plan::text_order`]), by its position in the enum's set: the
    /// field of a map keyed by the enum that holds its value.
    pub(super) fn text_order(&self, of: EnumId) -> Vec<usize> {
        let members = self.program.members(of);
        let bytes = self.m().each(members).map(String::len).fold(0usize, usize::saturating_add);
        let steps = usize::try_from(members.len().max(1).ilog2()).unwrap_or(usize::MAX).saturating_add(1);
        self.meter.charge(bytes.saturating_add(members.len()).saturating_mul(steps));
        primer_plan::text_order(members) // unmetered: charged above, each value compared about log n times
    }

    /// The values of the enum `of` in the order a map keyed by it holds
    /// them: text order.
    pub(super) fn keys_in_order(&self, of: EnumId) -> Vec<String> {
        let members = self.program.members(of);
        let mut keys = vec![String::new(); members.len()]; // unmetered: the enum's values, charged by `text_order`
        for (member, rank) in self.m().each(members.iter().zip(self.text_order(of))) {
            if let Some(slot) = keys.get_mut(rank) {
                slot.clone_from(member);
            }
        }
        keys
    }

    /// Turns the value on the stack, of type `have`, into one of type
    /// `want`, by [`Self::conversion`].
    pub(super) fn convert(&mut self, code: &mut Code<'_>, have: &Ty, want: &Ty) -> Gen {
        let conversion = self.conversion(have, want)?;
        self.convert_by(code, &conversion, want)
    }

    /// The code of `conversion`, whose value is of type `want`.
    fn convert_by(&mut self, code: &mut Code<'_>, conversion: &Conversion, want: &Ty) -> Gen {
        self.meter.charge(1);
        match (conversion, want) {
            (Conversion::Same, _) => {}
            (Conversion::Within(inner), Ty::Optional(want)) => {
                let none = code.label();
                let end = code.label();
                code.jump_if_none(none);
                self.convert_by(code, inner, want)?;
                code.i(Instr::Some);
                code.jump(end);
                code.place(none);
                code.of(Instr::None, &Ty::Optional(want.clone()));
                code.place(end);
            }
            (Conversion::Held(inner), Ty::Optional(want)) => {
                self.convert_by(code, inner, want)?;
                code.i(Instr::Some);
            }
            (Conversion::Items(inner), Ty::List(want)) => {
                let item = self.within(code.local())?;
                let head = self.within(code.start_map(item))?;
                code.i(Instr::Local(item));
                self.convert_by(code, inner, want)?;
                code.end_map(head, item);
            }
            (Conversion::Values(inner), Ty::Map { key: Key::Enum(key), value: want }) => {
                let count = self.program.members(*key).len();
                let width = self.within(Code::count(count))?;
                let whole = self.within(code.local())?;
                code.i(Instr::SetLocal(whole));
                for index in self.m().each(0..width) {
                    code.i(Instr::Local(whole));
                    code.i(Instr::Field(index));
                    self.convert_by(code, inner, want)?;
                }
                code.of(Instr::Record(width), &Ty::Map { key: Key::Enum(*key), value: want.clone() });
            }
            (Conversion::Retyped, want) => code.retype(want),
            _ => return Err(self.fault(&format!("a conversion {conversion:?} to a {want:?}"))),
        }
        Ok(())
    }

    /// A constant, as [`Self::convert`] turns a value: `value`, of type
    /// `have`, as a value of type `want`, by [`Self::conversion`] and
    /// [`Conversion::apply`].
    pub(super) fn convert_value(&mut self, value: Value, have: &Ty, want: &Ty) -> Result<Value, Stop> {
        let conversion = self.conversion(have, want)?;
        if conversion == Conversion::Same {
            return Ok(value);
        }
        self.meter.charge(usize::try_from(value.size().unwrap_or(MAX_VALUE_SIZE)).unwrap_or(usize::MAX));
        conversion.apply(value).ok_or_else(|| self.fault(&format!("a constant that is not of the type {have:?}")))
    }

    /// What a limit of the plan's code becomes: the program is too large.
    pub(super) fn within<T>(&mut self, result: Result<T, Past>) -> Result<T, Stop> {
        result.map_err(|past| {
            use primer_plan::limits::{MAX_LOCALS, MAX_NESTING, MAX_STACK};
            let message = match past {
                Past::Locals => format!("this names more than {MAX_LOCALS} values at once, counting each item a list walks and each value worked out on the way, and {MAX_LOCALS} is the most"),
                Past::Nesting => format!("this walks lists inside lists more than {MAX_NESTING} deep, and {MAX_NESTING} is the most"),
                Past::Stack => format!("this holds more than {MAX_STACK} values at once while it is worked out, and {MAX_STACK} is the most"),
            };
            self.too_large(crate::refusals::LIMIT_PLAN, &message)
        })
    }
}

/// How a value of one type becomes one of another, where the checker lets
/// the first stand for the second ([`Emit::conversion`]): worked out once
/// from the two types, and applied to the program's code, to a constant,
/// and, by a test's runner, to what a test's host answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conversion {
    /// The types are equal: nothing.
    Same,
    /// A value for its optional: the value turned, then held.
    Held(Box<Conversion>),
    /// An optional for another: `none` stays `none`, a value is turned.
    Within(Box<Conversion>),
    /// Each item of a list.
    Items(Box<Conversion>),
    /// Each value of a map.
    Values(Box<Conversion>),
    /// The same value, read as one of the other type: an enum's value as
    /// its text, or as the same value of an enum that holds each of its
    /// values, the plan holding each as its word; and a list, an optional
    /// or a map's values of them.
    Retyped,
}

impl Conversion {
    /// `value` turned, or `None` when it is not of the form the
    /// conversion's first type gives. It walks only as deep as the
    /// conversion, which is no deeper than the types it was worked out
    /// from.
    pub fn apply(&self, mut value: Value) -> Option<Value> {
        // A value's parts are taken out of it, not moved: it is dropped
        // by a walk of its own.
        Some(match self {
            Conversion::Same => value,
            Conversion::Held(inner) => Value::some(inner.apply(value)?),
            Conversion::Within(inner) => match &mut value {
                Value::None => Value::None,
                Value::Some(held) => {
                    let held = core::mem::replace(held.as_mut(), Value::None);
                    Value::some(inner.apply(held)?)
                }
                _ => return None,
            },
            Conversion::Items(inner) => {
                let Value::List(items) = &mut value else { return None };
                let items = core::mem::take(items);
                let mut out = Vec::new();
                for item in items { // unmetered: the value's size, charged where the compiler applies it
                    out.push(inner.apply(item)?);
                }
                Value::List(out)
            }
            Conversion::Values(inner) => {
                let Value::Record(values) = &mut value else { return None };
                let values = core::mem::take(values);
                let mut out = Vec::new();
                for one in values { // unmetered: the value's size, charged where the compiler applies it
                    out.push(inner.apply(one)?);
                }
                Value::Record(out)
            }
            Conversion::Retyped => value,
        })
    }
}
