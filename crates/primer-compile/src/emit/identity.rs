//! What a request that runs later and a call the host answers *are*: their
//! structure, with every name resolved to what it names, as a key
//! ([`Structure`]). Two of them are one row or one action exactly when
//! their keys are equal.
//!
//! A key is never printed text. Printed text is what a reader sees, and a
//! print can lose what tells two apart (a name read with no component to
//! look it up in once printed `…`, so `choose(label(first))` and
//! `choose(label(second))` were one action). A key is written by
//! [`Emit::structure`] alone, and [`Structure`]'s bytes are private to this
//! module, so nothing else makes one.
//!
//! **Injective.** Each node is written as a tag of its own, then what that
//! tag says follows, each part of fixed width or preceded by its length:
//! a position or an id is 8 bytes, a number its 8 bytes of bits, a text
//! its length and then its bytes, a list its count and then its items.
//! So the bytes are a prefix-free code of the tree: from the bytes, the
//! tree is read back one way, and two different trees never give the same
//! bytes. A read of a component's member writes the component's position
//! with the member's, so what a name resolves to is in the key, not the
//! name.
//!
//! **Metered.** One unit a node and one a byte of each literal, as
//! [`Emit::print`] is. When the budget runs out the program is refused
//! (`limit.work`), so a key cut short is never used for a plan.

use crate::checked::{Argument, Call, EntryField, Expr, ExprKind, Field, Part, Pattern, Read, Request, RouterCall, To};
use crate::syntax::Operator;

use super::Emit;

/// A key: the structure of a request or a call, every name resolved.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Structure(Vec<u8>);

impl Structure {
    /// How long it is, for the meter.
    pub(super) fn len(&self) -> usize {
        self.0.len()
    }
}

/// Each node's tag. No two share one.
mod tag {
    pub(super) const NUMBER: u8 = 1;
    pub(super) const TRUE: u8 = 2;
    pub(super) const FALSE: u8 = 3;
    pub(super) const TEXT: u8 = 4;
    pub(super) const NONE: u8 = 5;
    pub(super) const DURATION: u8 = 6;
    pub(super) const TEMPLATE: u8 = 7;
    pub(super) const TEMPLATE_TEXT: u8 = 8;
    pub(super) const TEMPLATE_VALUE: u8 = 9;
    pub(super) const LIST: u8 = 10;
    pub(super) const PROP: u8 = 11;
    pub(super) const STATE: u8 = 12;
    pub(super) const DERIVE: u8 = 13;
    pub(super) const PARAMETER: u8 = 14;
    pub(super) const FACT: u8 = 15;
    pub(super) const RESOURCE: u8 = 16;
    pub(super) const VALUE: u8 = 17;
    pub(super) const HERE: u8 = 19;
    pub(super) const FIELD_SHAPE: u8 = 20;
    pub(super) const INDEX: u8 = 23;
    pub(super) const UNWRAP: u8 = 24;
    pub(super) const CALL: u8 = 25;
    pub(super) const SHAPE: u8 = 26;
    pub(super) const PENDING: u8 = 27;
    pub(super) const NOT: u8 = 28;
    pub(super) const NEGATIVE: u8 = 29;
    pub(super) const BINARY: u8 = 30;
    pub(super) const IF: u8 = 31;
    pub(super) const MATCH: u8 = 32;
    pub(super) const REFUSED: u8 = 33;
    pub(super) const ABSENT: u8 = 34;
    pub(super) const PRESENT: u8 = 35;
    pub(super) const EXIT: u8 = 38;
    pub(super) const CASE_NONE: u8 = 45;
    pub(super) const CASE_ELSE: u8 = 46;
    pub(super) const SINCE: u8 = 47;
    pub(super) const MUTATION: u8 = 48;
    pub(super) const LET: u8 = 49;
    pub(super) const FAILED: u8 = 50;
    pub(super) const FAILURE: u8 = 51;
    pub(super) const ASKED: u8 = 52;
    pub(super) const READ_PENDING: u8 = 53;
    pub(super) const READ_FAILED: u8 = 54;
    pub(super) const READ_FAILURE: u8 = 55;
    pub(super) const CURRENT: u8 = 56;
    pub(super) const FIELD_ENTRY: u8 = 57;
    pub(super) const ROUTER: u8 = 58;
    pub(super) const VALID: u8 = 59;
    pub(super) const PROBLEM: u8 = 60;
    pub(super) const AS: u8 = 61;
    /// A case whose `case some(v)` gives a name, then its value.
    pub(super) const CASE_NAMES: u8 = 62;
    /// A case name read inside the key's own `match`: how many `case
    /// some(v)`s that give a name lie between the read and its case.
    pub(super) const MATCHED: u8 = 63;
    /// A case name read outside the key's own `match`es, a view's: its id.
    pub(super) const MATCHED_OUTSIDE: u8 = 64;
    pub(super) const ENV: u8 = 65;
    pub(super) const BUILTIN_LENGTH: u8 = 66;
    pub(super) const BUILTIN_ABS: u8 = 67;
    pub(super) const BUILTIN_MAP: u8 = 68;
    pub(super) const BUILTIN_FILTER: u8 = 69;
    pub(super) const CASE_ENUM: u8 = 70;
    pub(super) const BUILTIN_PARSE_DIGITS: u8 = 71;
    pub(super) const BUILTIN_PARSE_INT: u8 = 72;
    pub(super) const BUILTIN_PARSE_NUMBER: u8 = 73;
    pub(super) const SHAPE_EXPLICIT: u8 = 74;
    pub(super) const SHAPE_COPIED: u8 = 75;
    pub(super) const BUILTIN_FIND: u8 = 76;
    pub(super) const BUILTIN_ANY: u8 = 77;
    pub(super) const BUILTIN_ALL: u8 = 78;
    pub(super) const BUILTIN_COUNT: u8 = 79;
    pub(super) const BUILTIN_CONTAINS: u8 = 80;
    pub(super) const BUILTIN_REMOVE: u8 = 81;
    pub(super) const CASE_TEXT: u8 = 82;
    pub(super) const CASE_NUMBER: u8 = 83;
    pub(super) const BUILTIN_APPEND: u8 = 84;
    pub(super) const BUILTIN_TOGGLE: u8 = 85;
    pub(super) const IS_VARIANT: u8 = 86;
    pub(super) const TAGGED_VARIANT: u8 = 87;
    pub(super) const CASE_TAGGED_VARIANT: u8 = 88;
    pub(super) const HAS_SLOT: u8 = 89;
}

fn put(out: &mut Vec<u8>, tag: u8) {
    out.push(tag);
}

/// A position or an id: 8 bytes.
fn id(out: &mut Vec<u8>, value: usize) {
    out.extend_from_slice(&u64::try_from(value).unwrap_or(u64::MAX).to_le_bytes());
}

/// A number, by its bits: 8 bytes. A literal is finite, and `-0` and `0`
/// are two literals.
fn number(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_bits().to_le_bytes());
}

/// A text: its length, then its bytes.
fn text(out: &mut Vec<u8>, value: &str) {
    id(out, value.len());
    out.extend_from_slice(value.as_bytes());
}

/// Something that may be absent: a tag for each.
fn maybe(out: &mut Vec<u8>, value: Option<usize>) {
    match value {
        None => put(out, tag::ABSENT),
        Some(value) => {
            put(out, tag::PRESENT);
            id(out, value);
        }
    }
}

impl<'p> Emit<'p> {
    /// A request that runs later.
    pub(super) fn request_structure(&self, request: &Request) -> Structure {
        let mut out = Vec::new();
        match request {
            Request::Exit => put(&mut out, tag::EXIT),
        }
        Structure(out)
    }

    /// A count a read of the root reads: the source, then what the read
    /// gives each of its `parameters`, as [`Self::call_into`] writes a
    /// call, read in the root's code.
    pub(super) fn count_structure(&self, source: usize, parameters: usize, arguments: &[Argument]) -> Structure {
        let mut out = Vec::new();
        self.called_into(&mut out, source, parameters, arguments, self.root_index());
        Structure(out)
    }

    /// A call: the function, then each argument by what it fills, in the
    /// order [`Emit::call_text`] reads them (the first for each parameter).
    fn call_into(&self, out: &mut Vec<u8>, function: usize, arguments: &[Argument], component: Option<usize>) {
        let program = self.program;
        let parameters = program.functions.get(function).map_or(0, |declared| declared.parameters.len());
        self.called_into(out, function, parameters, arguments, component);
    }

    /// [`Self::call_into`] of what is declared at `callee`, with this many
    /// parameters.
    fn called_into(&self, out: &mut Vec<u8>, callee: usize, parameters: usize, arguments: &[Argument], component: Option<usize>) {
        put(out, tag::CALL);
        id(out, callee);
        let mut by_parameter: Vec<Option<&Argument>> = Vec::new();
        for _ in self.m().each(0..parameters) {
            by_parameter.push(None);
        }
        for argument in self.m().each(arguments) {
            let To::Parameter(at) = &argument.to;
            if let Some(slot @ None) = by_parameter.get_mut(*at) {
                *slot = Some(argument);
            }
        }
        id(out, by_parameter.len());
        for given in self.m().each(&by_parameter) {
            match given {
                None => put(out, tag::ABSENT),
                Some(given) => {
                    put(out, tag::PRESENT);
                    self.structure(out, &given.value, component);
                }
            }
        }
    }

    /// Writes `expr`'s structure, read in `component`'s code. It recurses
    /// once for each node, which the reader bounds.
    pub(super) fn structure(&self, out: &mut Vec<u8>, expr: &Expr, component: Option<usize>) {
        if !self.meter.charge(1) {
            return;
        }
        match &expr.kind {
            ExprKind::Number(value) => {
                put(out, tag::NUMBER);
                number(out, *value);
            }
            ExprKind::Boolean(value) => put(out, if *value { tag::TRUE } else { tag::FALSE }),
            ExprKind::Text(value) => {
                self.meter.charge(value.len());
                put(out, tag::TEXT);
                text(out, value);
            }
            ExprKind::None => put(out, tag::NONE),
            ExprKind::Duration(duration) => {
                put(out, tag::DURATION);
                id(out, usize::try_from(duration.count).unwrap_or(usize::MAX));
                put(out, duration.unit as u8);
            }
            ExprKind::Template(parts) => {
                put(out, tag::TEMPLATE);
                id(out, parts.len());
                for part in self.m().each(parts) {
                    match part {
                        Part::Text(value) => {
                            self.meter.charge(value.len());
                            put(out, tag::TEMPLATE_TEXT);
                            text(out, value);
                        }
                        Part::Value(value) => {
                            put(out, tag::TEMPLATE_VALUE);
                            self.structure(out, value, component);
                        }
                    }
                }
            }
            ExprKind::List(items) => {
                put(out, tag::LIST);
                id(out, items.len());
                for item in self.m().each(items) {
                    self.structure(out, item, component);
                }
            }
            ExprKind::Read(read) => {
                let member = |out: &mut Vec<u8>, which: u8, index: usize| {
                    put(out, which);
                    maybe(out, component);
                    id(out, index);
                };
                match read {
                    Read::Prop(index) => member(out, tag::PROP, *index),
                    Read::State(index) => member(out, tag::STATE, *index),
                    Read::Derive(index) => member(out, tag::DERIVE, *index),
                    Read::Parameter(index) => {
                        put(out, tag::PARAMETER);
                        id(out, *index);
                    }
                    Read::Fact(fact) => {
                        put(out, tag::FACT);
                        id(out, fact.0);
                    }
                    Read::Resource(resource) => {
                        put(out, tag::RESOURCE);
                        id(out, resource.0);
                    }
                    // One value is one key, whatever order its enum is
                    // written in: its set and its position there.
                    Read::Value { of, value } => {
                        put(out, tag::VALUE);
                        id(out, of.set);
                        id(out, *value);
                    }
                    Read::AppOpen => put(out, tag::HERE),
                    Read::Mutation(index) => {
                        put(out, tag::MUTATION);
                        id(out, *index);
                    }
                    Read::Asked(index) => {
                        put(out, tag::ASKED);
                        id(out, *index);
                    }
                    Read::Let(index) => {
                        put(out, tag::LET);
                        id(out, *index);
                    }
                    // Two keys whose `match`es are written alike are one,
                    // whatever ids the checker gave their cases.
                    Read::Matched(of) => {
                        let names = self.case_names.borrow();
                        match names.iter().rev().position(|named| named == of) { // unmetered: one for each case name in reach, at most one for each `match` around the read
                            Some(between) => {
                                put(out, tag::MATCHED);
                                id(out, between);
                            }
                            None => {
                                put(out, tag::MATCHED_OUTSIDE);
                                id(out, *of);
                            }
                        }
                    }
                }
            }
            ExprKind::Field { of, field } => {
                match field {
                    Field::Shape { shape, index } => {
                        put(out, tag::FIELD_SHAPE);
                        id(out, shape.0);
                        id(out, *index);
                    }
                    Field::Entry(entry) => {
                        put(out, tag::FIELD_ENTRY);
                        match entry {
                            EntryField::Id => put(out, 0),
                            EntryField::Name => put(out, 1),
                            EntryField::Params => put(out, 2),
                            EntryField::Param { name, .. } => {
                                self.meter.charge(name.len());
                                put(out, 3);
                                text(out, name);
                            }
                            EntryField::Presented => put(out, 4),
                        }
                    }
                }
                self.structure(out, of, component);
            }
            ExprKind::Index { of, index } => {
                put(out, tag::INDEX);
                self.structure(out, of, component);
                self.structure(out, index, component);
            }
            ExprKind::Unwrap(inner) => {
                put(out, tag::UNWRAP);
                self.structure(out, inner, component);
            }
            // A value turned to its place's type, which the place fixes.
            ExprKind::As(inner) => {
                put(out, tag::AS);
                self.structure(out, inner, component);
            }
            ExprKind::Call(call) => match call {
                Call::Function { function, arguments, .. } => {
                    self.call_into(out, function.0, arguments, component);
                }
                Call::Shape { shape, spread, fields } => {
                    put(out, tag::SHAPE);
                    id(out, shape.0);
                    match spread {
                        Some(base) => {
                            put(out, 1);
                            self.structure(out, base, component);
                        }
                        None => put(out, 0),
                    }
                    id(out, fields.len());
                    for field in self.m().each(fields) {
                        match field {
                            crate::checked::ShapeField::Explicit(value) => {
                                put(out, tag::SHAPE_EXPLICIT);
                                self.structure(out, value, component);
                            }
                            crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                                put(out, tag::SHAPE_COPIED);
                                id(out, src_shape.0);
                                id(out, *src_index);
                            }
                        }
                    }
                }
                Call::TaggedVariant { of, variant, arguments } => {
                    put(out, tag::TAGGED_VARIANT);
                    id(out, of.0);
                    id(out, *variant);
                    id(out, arguments.len());
                    for arg in self.m().each(arguments) {
                        self.structure(out, arg, component);
                    }
                }
                Call::Pending(mutation) => {
                    put(out, tag::PENDING);
                    id(out, *mutation);
                }
                Call::Failed(mutation) => {
                    put(out, tag::FAILED);
                    id(out, *mutation);
                }
                Call::Failure(mutation) => {
                    put(out, tag::FAILURE);
                    id(out, *mutation);
                }
                Call::ReadPending(read) => {
                    put(out, tag::READ_PENDING);
                    id(out, *read);
                }
                Call::ReadFailed(read) => {
                    put(out, tag::READ_FAILED);
                    id(out, *read);
                }
                Call::ReadFailure(read) => {
                    put(out, tag::READ_FAILURE);
                    id(out, *read);
                }
                Call::Current(read) => {
                    put(out, tag::CURRENT);
                    id(out, *read);
                }
                Call::Since(of) => {
                    put(out, tag::SINCE);
                    self.structure(out, of, component);
                }
                Call::Env(field) => {
                    put(out, tag::ENV);
                    id(out, field.index());
                }
                Call::HasSlot(slot) => {
                    put(out, tag::HAS_SLOT);
                    match slot {
                        None => put(out, tag::ABSENT),
                        Some(name) => {
                            put(out, tag::PRESENT);
                            text(out, name);
                        }
                    }
                }
                Call::BuiltinLength(of) => {
                    put(out, tag::BUILTIN_LENGTH);
                    self.structure(out, of, component);
                }
                Call::BuiltinAbs(of) => {
                    put(out, tag::BUILTIN_ABS);
                    self.structure(out, of, component);
                }
                Call::BuiltinParseDigits { text, width } => {
                    put(out, tag::BUILTIN_PARSE_DIGITS);
                    self.structure(out, text, component);
                    self.structure(out, width, component);
                }
                Call::BuiltinParseInt(of) => {
                    put(out, tag::BUILTIN_PARSE_INT);
                    self.structure(out, of, component);
                }
                Call::BuiltinParseNumber(of) => {
                    put(out, tag::BUILTIN_PARSE_NUMBER);
                    self.structure(out, of, component);
                }
                Call::BuiltinMap { list, item_id, body } => {
                    put(out, tag::BUILTIN_MAP);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinFilter { list, item_id, body } => {
                    put(out, tag::BUILTIN_FILTER);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinFind { list, item_id, body } => {
                    put(out, tag::BUILTIN_FIND);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinAny { list, item_id, body } => {
                    put(out, tag::BUILTIN_ANY);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinAll { list, item_id, body } => {
                    put(out, tag::BUILTIN_ALL);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinCount { list, item_id, body } => {
                    put(out, tag::BUILTIN_COUNT);
                    self.structure(out, list, component);
                    self.case_names.borrow_mut().push(*item_id);
                    self.structure(out, body, component);
                    self.case_names.borrow_mut().pop();
                }
                Call::BuiltinContains { list, value } => {
                    put(out, tag::BUILTIN_CONTAINS);
                    self.structure(out, list, component);
                    self.structure(out, value, component);
                }
                Call::BuiltinRemove { list, value } => {
                    put(out, tag::BUILTIN_REMOVE);
                    self.structure(out, list, component);
                    self.structure(out, value, component);
                }
                Call::BuiltinAppend { list, value } => {
                    put(out, tag::BUILTIN_APPEND);
                    self.structure(out, list, component);
                    self.structure(out, value, component);
                }
                Call::BuiltinToggle { list, value } => {
                    put(out, tag::BUILTIN_TOGGLE);
                    self.structure(out, list, component);
                    self.structure(out, value, component);
                }
                Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => {
                    self.structure(out, of, component);
                }
                Call::Valid { shape, of } => {
                    put(out, tag::VALID);
                    id(out, shape.0);
                    self.structure(out, of, component);
                }
                Call::Problem { shape, field, of } => {
                    put(out, tag::PROBLEM);
                    id(out, shape.0);
                    id(out, *field);
                    self.structure(out, of, component);
                }
                Call::Router(call) => {
                    put(out, tag::ROUTER);
                    match call {
                        RouterCall::New => put(out, 0),
                        RouterCall::Path { route, values } => {
                            put(out, 1);
                            id(out, *route);
                            id(out, values.len());
                            for value in self.m().each(values) {
                                self.structure(out, value, component);
                            }
                        }
                        RouterCall::Change { change, router, place } => {
                            put(out, 2);
                            put(out, *change as u8);
                            self.structure(out, router, component);
                            if let Some(place) = place {
                                self.structure(out, place, component);
                            }
                        }
                        RouterCall::Top { router } => {
                            put(out, 3);
                            self.structure(out, router, component);
                        }
                        RouterCall::Depth { router } => {
                            put(out, 4);
                            self.structure(out, router, component);
                        }
                        RouterCall::Query { entry, name } => {
                            put(out, 5);
                            text(out, name);
                            self.structure(out, entry, component);
                        }
                    }
                }
            },
            ExprKind::Not(inner) => {
                put(out, tag::NOT);
                self.structure(out, inner, component);
            }
            ExprKind::Negative(inner) => {
                put(out, tag::NEGATIVE);
                self.structure(out, inner, component);
            }
            ExprKind::Binary { operator, left, right } => {
                put(out, tag::BINARY);
                put(out, *operator as u8);
                self.structure(out, left, component);
                self.structure(out, right, component);
            }
            // The same as `value == none` written out.
            ExprKind::Given { value, equal } => {
                let operator = if *equal { Operator::Equal } else { Operator::NotEqual };
                put(out, tag::BINARY);
                put(out, operator as u8);
                self.structure(out, value, component);
                put(out, tag::NONE);
            }
            ExprKind::If { condition, then, otherwise } => {
                put(out, tag::IF);
                self.structure(out, condition, component);
                self.structure(out, then, component);
                self.structure(out, otherwise, component);
            }
            ExprKind::IsVariant { value, of, variant } => {
                put(out, tag::IS_VARIANT);
                id(out, of.0);
                id(out, *variant);
                self.structure(out, value, component);
            }
            ExprKind::Match { value, cases } => {
                put(out, tag::MATCH);
                self.structure(out, value, component);
                id(out, cases.len());
                for case in self.m().each(cases) {
                    match &case.pattern {
                        Pattern::None | Pattern::NotGiven => put(out, tag::CASE_NONE),
                        Pattern::Else => put(out, tag::CASE_ELSE),
                        Pattern::Enum { of, values } => {
                            put(out, tag::CASE_ENUM);
                            id(out, of.set);
                            id(out, values.len());
                            for &v in self.m().each(values) {
                                id(out, v);
                            }
                        }
                        Pattern::TaggedVariant { of, alts } => {
                            put(out, tag::CASE_TAGGED_VARIANT);
                            id(out, of.0);
                            id(out, alts.len());
                            for alt in self.m().each(alts) {
                                id(out, alt.variant);
                                id(out, alt.field_indices.len());
                                for &fidx in self.m().each(&alt.field_indices) {
                                    id(out, fidx);
                                }
                            }
                        }
                        Pattern::Text(values) => {
                            put(out, tag::CASE_TEXT);
                            id(out, values.len());
                            for v in self.m().each(values) {
                                text(out, v);
                            }
                        }
                        Pattern::Number(values) => {
                            put(out, tag::CASE_NUMBER);
                            id(out, values.len());
                            for &v in self.m().each(values) {
                                let canonical = if v == 0.0 { 0.0 } else { v };
                                out.extend_from_slice(&canonical.to_bits().to_le_bytes());
                            }
                        }
                    }
                    let pushed_start = self.case_names.borrow().len();
                    if let Some(named) = case.declares {
                        put(out, tag::CASE_NAMES);
                        self.case_names.borrow_mut().push(named);
                    }
                    for &(mid, _) in self.m().each(&case.bindings) {
                        put(out, tag::CASE_NAMES);
                        self.case_names.borrow_mut().push(mid);
                    }
                    self.structure(out, &case.value, component);
                    self.case_names.borrow_mut().truncate(pushed_start);
                }
            }
            ExprKind::Refused => put(out, tag::REFUSED),
        }
    }
}
