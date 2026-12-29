//! The plan type of each value the emitter's code holds, worked out for
//! every instruction as the machine works out the value
//! (`nux-machine`'s evaluator, `eval.rs` and `arith.rs`).
//!
//! The loader types few instructions, so a plan that loads may still trip
//! when it runs. This layer is the proof it does not: every instruction
//! the emitter writes goes through [`apply`], which takes the types of its
//! operands from the stack and gives the type of what it leaves, exactly as
//! the machine computes it. Operands the machine would not take are never
//! written: [`Untyped::NoInstruction`] when the plan has no instruction for
//! values of those kinds (the program is refused), [`Untyped::Fault`] when
//! the emitter wrote something it should not have.
//!
//! Every type an instruction leaves is held to the machine's bound on how
//! deep a value nests ([`measured`], `limit.type_nesting`), counted as the
//! checker counts a type. The checker held every type a program writes or
//! works out to that bound; what this layer adds is the level the machine
//! wraps a value in and no type writes: `Resource`'s and `ReadValue`'s
//! `some` and a mutation's, here, and the record of what a call is handed,
//! where [`super::code::Code`] takes it. Each place that adds one names
//! itself in the refusal ([`Holds`]).
//!
//! The types are the checker's own [`Ty`], read as plan types: a `T?` is
//! the plan's optional of `T`, and a `T??`, which the language reads as a
//! `T?`, is the plan's optional of an optional, as the machine makes one
//! (`Item` of a list of optionals).
//!
//! | Instruction | Takes | Gives |
//! |---|---|---|
//! | `Number`, `Bool`, `Duration`, `Moment`, `Text` | | its kind; a `Text` that is an enum's word, the enum named ([`super::code::Code::word`]) |
//! | `None` | | the optional named |
//! | `Const`, `Slot`,`Derive`, `Own`, `Prop`, `Param`, `Fact` | | the row's or the value's type, named |
//! | `Resource` | | an optional of the row's type: `none` until it is ready |
//! | `Here` | | `boolean` |
//! | `Since` | `moment` | `duration` |
//! | `SinceFact` | | `duration?`: `none` while the fact never was true |
//! | `Local` | | what the local was set to |
//! | `SetLocal` | `T` | (the local holds `T`) |
//! | `Some` | `T` | `T?`, however optional `T` already is |
//! | `Unwrap` | `T?` | `T` |
//! | `Not` | `boolean` | `boolean` |
//! | `Negate` | `number` or `duration` | the same |
//! | `Add` | two numbers; two durations; a moment and a duration either way | a number; a duration; a moment |
//! | `Subtract` | two numbers; two durations; a moment less a duration; two moments | a number; a duration; a moment; a duration |
//! | `Multiply`, `Divide`, `Remainder` | two numbers | a number |
//! | `Less`, `LessOrEqual`, `Greater`, `GreaterOrEqual` | two numbers, two durations or two moments | `boolean` |
//! | `Equal`, `NotEqual` | two values of one type | `boolean` |
//! | `Concat` | two texts | a text |
//! | `Call` of `number_text` | a number | a text |
//! | `Call` of `abs`; of `length` | a number; a list | a number |
//! | `Field(i)` | a shape, or a map keyed by an enum | its `i`th field's type, or the map's value type |
//! | `Item` | a list of `T`, a number | `T?`, however optional `T` already is |
//! | `Record(n)` | the named shape's or map's fields | the shape or the map |
//! | `List(n)` | `n` values of the named list's element | the list |
//! | `StoreSlot`, `StoreOwn` | the slot's type | |
//! | `Dismiss` | `string?` | |
//! | `Go`, `Back`, `Exit` | | |
//! | `Mutation`, `MutationFailure` | | the mutation's `T?`, the `Failure?` |
//! | `MutationPending`, `MutationFailed` | | `boolean` |
//! | `ClearMutation`, `Refresh` | | |
//! | `ReadValue`, `ReadFailure` | | the read's answer `T` inside an optional of its own (`T??` for an answer of `T?`), the `Failure?` |
//! | `ReadPending`, `ReadFailed`, `ReadCurrent` | | `boolean` |
//! | `SendInto`, `Send`, `CallProp` (a record, then the call) | the declared values in order | |
//! | `JumpIfFalse` | `boolean` | |
//! | `JumpIfNone` | `T?` | `T` where it goes on; nothing where it jumps |
//! | `Map` (a region) | a list of `T`, its item a local holding `T` | after `EndRegion` takes the region's `R`, a list of `R` |
//!
//! The machine compares any two values with `Equal`, but values of two
//! plan types are never equal, so a comparison of two types is the
//! emitter's mistake. It has no instruction that scales a length of time
//! by a number, nor one that turns a number of milliseconds into a length
//! of time: `duration * number` and `duration / number` have no plan.

use primer_plan::limits::MAX_VALUE_DEPTH;
use primer_plan::{Builtin, Instr, RouterOp};

use crate::checked::{Checked, Key, Ty};
use crate::refusals::Kind;
use crate::syntax::Operator;
use crate::words;

/// Why an instruction cannot be written where it is.
#[derive(Debug, Clone)]
pub(super) enum Untyped {
    /// The machine takes no operands of these kinds for this instruction:
    /// the plan has no instruction for what the program asks. `instr` is
    /// what the program wrote: an operator, `not`, or a built-in's name.
    NoInstruction { instr: &'static str, takes: &'static str, given: Vec<Ty> },
    /// One run of the body would make more of `what` than the machine
    /// takes in one run (`most`), on some path: a second call of an action
    /// prop (`action.per_run`), or a count past a limit (`limit.per_run`),
    /// as `kind` says ([`super::code::Code`]'s paths).
    PerRun { kind: Kind, what: &'static str, observed: u32, most: u32 },
    /// A length of time from `since` used as the machine's rule of time
    /// does not take: combined with another, scaled or negated, which it
    /// trips on (`since.combined`), or, where the body is read again as
    /// time passes, used as it is now (`since.stale`).
    Time { combined: bool },
    /// A value the code would hold is more than
    /// [`MAX_VALUE_DEPTH`](primer_plan::limits::MAX_VALUE_DEPTH) levels deep,
    /// which the machine trips on (`limit.type_nesting`): `levels` deep, and,
    /// where the machine holds the value one level deeper than its type, the
    /// place that adds the level ([`Holds`]).
    TooDeep { levels: u32, holds: Option<Held> },
    /// The emitter wrote something the machine would trip on.
    Fault(String),
}

/// Where the machine holds a value one level deeper than its type, named by
/// the program's own name for it: the one level the checker's count of the
/// type does not see.
#[derive(Debug, Clone, Copy)]
pub(super) enum Holds<'n> {
    /// What a call is handed, held as one record of the values it takes: a
    /// send's, a source's, an action prop's.
    Handed(&'n str),
    /// An answer, held inside a `some` until it comes: a read's, a
    /// mutation's, the answer a send's steps give.
    Answer(&'n str),
    /// A value the host hands in on the client, held inside a `some` until
    /// it is ready: a `resource`.
    Resource(&'n str),
}

/// [`Holds`], kept with a refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Held {
    Handed(String),
    Answer(String),
    Resource(String),
}

impl Holds<'_> {
    pub(super) fn kept(self) -> Held {
        match self {
            Holds::Handed(name) => Held::Handed(name.to_string()),
            Holds::Answer(name) => Held::Answer(name.to_string()),
            Holds::Resource(name) => Held::Resource(name.to_string()),
        }
    }
}

/// A value of the type `ty` held, or [`Untyped::TooDeep`] when it is more
/// levels deep than the machine holds a value.
pub(super) fn measured(program: &Checked, ty: &Ty) -> Result<(), Untyped> {
    let levels = program.depth(ty);
    if levels > MAX_VALUE_DEPTH {
        return Err(Untyped::TooDeep { levels, holds: None });
    }
    Ok(())
}

fn fault(message: impl Into<String>) -> Untyped {
    Untyped::Fault(message.into())
}

/// The top value of the stack, taken.
pub(super) fn pop(stack: &mut Vec<Ty>, instr: &str) -> Result<Ty, Untyped> {
    stack.pop().ok_or_else(|| fault(format!("`{instr}` takes a value from an empty stack")))
}

/// The top `count` values, taken, the deepest first.
fn pop_many(stack: &mut Vec<Ty>, count: usize, instr: &str) -> Result<Vec<Ty>, Untyped> {
    let Some(from) = stack.len().checked_sub(count) else {
        return Err(fault(format!("`{instr}` takes {count} values from a stack of {}", stack.len())));
    };
    Ok(stack.split_off(from))
}

/// The type named for an instruction that reads a row or makes a value.
fn named<'t>(hint: Option<&'t Ty>, instr: &str) -> Result<&'t Ty, Untyped> {
    hint.ok_or_else(|| fault(format!("`{instr}` written with no type named")))
}

/// Requires each value taken to be of the type its place declares.
pub(super) fn each_is(taken: &[Ty], declared: &[&Ty], instr: &str) -> Result<(), Untyped> {
    if taken.len() != declared.len() {
        return Err(fault(format!("`{instr}` takes {} values and was given {}", declared.len(), taken.len())));
    }
    for (index, (have, want)) in taken.iter().zip(declared).enumerate() { // unmetered: at most MAX_STACK values, each charged as its op was
        if have != *want {
            return Err(fault(format!("`{instr}` takes a {want:?} as its value {index}, and was given a {have:?}")));
        }
    }
    Ok(())
}

fn no_instruction(instr: &'static str, takes: &'static str, given: Vec<Ty>) -> Untyped {
    Untyped::NoInstruction { instr, takes, given }
}

/// What `instr` does to the types on the stack and in the locals, as the
/// machine does it to the values. `hint` names the type of what a read or
/// a made value gives, which only the row or the value knows. The jumps
/// and regions are the caller's ([`super::code::Code`]), which keeps a
/// stack for each place code is reached from.
pub(super) fn apply(program: &Checked, instr: &Instr, hint: Option<&Ty>, stack: &mut Vec<Ty>, locals: &mut [Option<Ty>]) -> Result<(), Untyped> {
    let given = match instr {
        Instr::Number(_) => Some(Ty::Number),
        Instr::Bool(_)
        | Instr::MutationPending(_)
        | Instr::MutationFailed(_)
        | Instr::ReadPending(_)
        | Instr::ReadFailed(_)
        | Instr::ReadCurrent(_)
        | Instr::AppOpen => Some(Ty::Boolean),
        Instr::Text(_) => Some(Ty::Text),
        // What the environment is: whether the scheme is dark and whether
        // the host places the platform's controls, booleans; any other of
        // its values, a number.
        Instr::Env(field) if field.is_boolean() => Some(Ty::Boolean),
        Instr::Env(field) if field.is_text() => Some(Ty::Text),
        Instr::Env(_) => Some(Ty::Number),
        Instr::Duration(_) => Some(Ty::Duration),
        Instr::Moment(_) => Some(Ty::Moment),
        Instr::None => {
            let ty = named(hint, "None")?;
            if !matches!(ty, Ty::Optional(_)) {
                return Err(fault(format!("`None` written as a {ty:?}")));
            }
            Some(ty.clone())
        }
        Instr::Const(_)
        | Instr::Slot(_)
        | Instr::Derive(_)
        | Instr::Own(_)
        | Instr::Prop(_)
        | Instr::Param(_)
        | Instr::Fact(_)
        | Instr::Mutation(_)
        | Instr::MutationFailure { .. }
        | Instr::ReadValue(_)
        | Instr::ReadFailure { .. } => {
            Some(named(hint, "a read")?.clone())
        }
        // The machine gives a ready resource's value inside an optional,
        // and `none` until it is ready.
        Instr::Resource(_) => Some(Ty::Optional(Box::new(named(hint, "Resource")?.clone()))),
        Instr::Local(local) => match locals.get(usize::from(*local)) {
            Some(Some(ty)) => Some(ty.clone()),
            Some(None) => return Err(fault(format!("local {local} read before it is set"))),
            None => return Err(fault(format!("local {local} is not this body's"))),
        },
        Instr::SetLocal(local) => {
            let ty = pop(stack, "SetLocal")?;
            let Some(held) = locals.get_mut(usize::from(*local)) else {
                return Err(fault(format!("local {local} is not this body's")));
            };
            match held {
                Some(held) if *held != ty => return Err(fault(format!("local {local} holds a {held:?} and is set to a {ty:?}"))),
                _ => *held = Some(ty),
            }
            None
        }
        // `Value::some`: one optional more, never folded into one already
        // there.
        Instr::Some => Some(Ty::Optional(Box::new(pop(stack, "Some")?))),
        Instr::Unwrap => match pop(stack, "Unwrap")? {
            Ty::Optional(inner) => Some(*inner),
            other => return Err(fault(format!("`Unwrap` of a {other:?}"))),
        },
        Instr::Since => match pop(stack, "Since")? {
            Ty::Moment => Some(Ty::Duration),
            other => return Err(fault(format!("`Since` of a {other:?}"))),
        },
        Instr::SinceFact(_) => Some(Ty::Optional(Box::new(Ty::Duration))),
        Instr::Not => match pop(stack, "Not")? {
            Ty::Boolean => Some(Ty::Boolean),
            other => return Err(no_instruction(words::NOT, "a boolean", vec![other])),
        },
        Instr::Negate => match pop(stack, "Negate")? {
            ty @ (Ty::Number | Ty::Duration) => Some(ty),
            other => return Err(no_instruction(words::MINUS, "a number or a length of time", vec![other])),
        },
        Instr::Add | Instr::Subtract | Instr::Multiply | Instr::Divide | Instr::Remainder => {
            let right = pop(stack, "an arithmetic instruction")?;
            let left = pop(stack, "an arithmetic instruction")?;
            Some(arithmetic(instr, left, right)?)
        }
        Instr::Less | Instr::LessOrEqual | Instr::Greater | Instr::GreaterOrEqual => {
            let right = pop(stack, "a comparison")?;
            let left = pop(stack, "a comparison")?;
            match (&left, &right) {
                (Ty::Number, Ty::Number) | (Ty::Duration, Ty::Duration) | (Ty::Moment, Ty::Moment) => Some(Ty::Boolean),
                _ => {
                    let operator = match instr {
                        Instr::Less => Operator::Less,
                        Instr::LessOrEqual => Operator::AtMost,
                        Instr::Greater => Operator::Greater,
                        _ => Operator::AtLeast,
                    };
                    return Err(no_instruction(words::spelled(operator), "two numbers, two lengths of time or two moments", vec![left, right]));
                }
            }
        }
        Instr::Equal | Instr::NotEqual => {
            let right = pop(stack, "Equal")?;
            let left = pop(stack, "Equal")?;
            if left != right {
                return Err(fault(format!("a comparison of a {left:?} and a {right:?}, which are never equal")));
            }
            Some(Ty::Boolean)
        }
        Instr::Concat => {
            let right = pop(stack, "Concat")?;
            let left = pop(stack, "Concat")?;
            match (&left, &right) {
                (Ty::Text, Ty::Text) => Some(Ty::Text),
                _ => return Err(no_instruction(words::PLUS, "two texts", vec![left, right])),
            }
        }
        Instr::Call(number) => {
            let Some(builtin) = Builtin::from_number(*number) else {
                return Err(fault(format!("a call of built-in {number}, which the machine does not have")));
            };
            if builtin == Builtin::ParseDigits {
                let width = pop(stack, "Call")?;
                let text = pop(stack, "Call")?;
                match (&text, &width) {
                    (Ty::Text, Ty::Number) => Some(Ty::Optional(Box::new(Ty::Number))),
                    _ => return Err(no_instruction(builtin.name(), "a string and a number", vec![text, width])),
                }
            } else if builtin == Builtin::Append {
                let value = pop(stack, "Call")?;
                let list = pop(stack, "Call")?;
                match (&list, &value) {
                    (Ty::List(element), val) if element.as_ref() == val => Some(list),
                    _ => return Err(no_instruction(builtin.name(), "a list and a matching element", vec![list, value])),
                }
            } else {
                let argument = pop(stack, "Call")?;
                match (builtin, &argument) {
                    (Builtin::NumberText, Ty::Number) => Some(Ty::Text),
                    (Builtin::Abs, Ty::Number) | (Builtin::Length, Ty::List(_)) => Some(Ty::Number),
                    (Builtin::ParseInt | Builtin::ParseNumber, Ty::Text) => Some(Ty::Optional(Box::new(Ty::Number))),
                    (Builtin::Length, _) => return Err(no_instruction("length", "a list", vec![argument])),
                    (Builtin::Abs | Builtin::NumberText, _) => return Err(no_instruction(builtin.name(), "a number", vec![argument])),
                    (Builtin::ParseInt | Builtin::ParseNumber, _) => return Err(no_instruction(builtin.name(), "a string", vec![argument])),
                    (Builtin::ParseDigits | Builtin::Append, _) => unreachable!(),
                }
            }
        }
        Instr::Field(index) => {
            let of = pop(stack, "Field")?;
            let index = usize::from(*index);
            Some(match &of {
                Ty::Shape(shape) => {
                    let field = program.shapes.get(shape.0).and_then(|shape| shape.fields.get(index));
                    field.map(|field| field.ty.clone()).ok_or_else(|| fault(format!("field {index} of a shape that has none")))?
                }
                Ty::TaggedEnum(_) if index == 0 => Ty::Text,
                Ty::Map { key: Key::Enum(key), value } => {
                    let count = program.members(*key).len();
                    if index >= count {
                        return Err(fault(format!("field {index} of a map of {count} values")));
                    }
                    value.as_ref().clone()
                }
                other => return Err(fault(format!("`Field` of a {other:?}"))),
            })
        }
        // `Value::some(item)`: an item that is itself optional comes as
        // one optional inside another.
        Instr::Item => {
            let index = pop(stack, "Item")?;
            let list = pop(stack, "Item")?;
            match (list, index) {
                (Ty::List(element), Ty::Number) => Some(Ty::Optional(element)),
                (list, index) => return Err(fault(format!("`Item` of a {list:?} by a {index:?}"))),
            }
        }
        // Whether a record passes its rules, a boolean; the word of the
        // first rule a field's value breaks, an optional text.
        Instr::Valid(_) => {
            pop(stack, "Valid")?;
            Some(Ty::Boolean)
        }
        Instr::Problem(_) => {
            pop(stack, "Problem")?;
            Some(Ty::Optional(Box::new(Ty::Text)))
        }
        Instr::Record(count) => {
            let ty = named(hint, "Record")?;
            let taken = pop_many(stack, usize::from(*count), "Record")?;
            let fields: Vec<&Ty> = match ty {
                Ty::Shape(shape) => {
                    let declared = program.shapes.get(shape.0).ok_or_else(|| fault("a record of a shape that is not declared"))?;
                    declared.fields.iter().map(|field| &field.ty).collect() // unmetered: a shape's fields, charged where they were written
                }
                Ty::Map { key: Key::Enum(key), value } => {
                    let count = program.members(*key).len();
                    std::iter::repeat_n(value.as_ref(), count).collect() // unmetered: one for each value written, charged where it was written
                }
                other => return Err(fault(format!("a record written as a {other:?}"))),
            };
            each_is(&taken, &fields, "Record")?;
            Some(ty.clone())
        }
        Instr::List(count) => {
            let ty = named(hint, "List")?;
            let Ty::List(element) = ty else {
                return Err(fault(format!("a list written as a {ty:?}")));
            };
            let taken = pop_many(stack, usize::from(*count), "List")?;
            let declared: Vec<&Ty> = std::iter::repeat_n(element.as_ref(), taken.len()).collect(); // unmetered: one for each value written, charged where it was written
            each_is(&taken, &declared, "List")?;
            Some(ty.clone())
        }
        Instr::StoreSlot(_) | Instr::StoreOwn(_) => {
            let ty = named(hint, "a store")?;
            let value = pop(stack, "a store")?;
            each_is(&[value], &[ty], "a store")?;
            None
        }
        // The plan's instructions of the old routes: never written since
        // the router form.
        Instr::Go { .. } | Instr::Back | Instr::Dismiss => return Err(fault("an instruction of the old routes, never written since the router form")),
        Instr::Exit | Instr::ClearMutation(_) | Instr::Refresh(_) | Instr::Fire { .. } => None,
        Instr::Haptic { has_intensity } => {
            if *has_intensity {
                let intensity = pop(stack, "Haptic intensity")?;
                each_is(&[intensity], &[&Ty::Number], "Haptic intensity")?;
            }
            let preset = pop(stack, "Haptic preset")?;
            if !matches!(preset, Ty::Text | Ty::Enum(_)) {
                return Err(fault(format!("a haptic preset of type {preset:?}")));
            }
            None
        }
        // A call's answer: a value of the send's answer type, a shape.
        Instr::Answer => {
            let ty = named(hint, "Answer")?;
            let value = pop(stack, "Answer")?;
            each_is(&[value], &[ty], "Answer")?;
            None
        }
        Instr::JumpIfFalse(_) => {
            let condition = pop(stack, "JumpIfFalse")?;
            each_is(&[condition], &[&Ty::Boolean], "JumpIfFalse")?;
            None
        }
        Instr::Jump(_) => None,
        Instr::Router(op) => router(op, stack)?,
        // `JumpIfNone`, a region's ends and the calls are typed where they
        // are written ([`super::code::Code`]); the rest the emitter never
        // writes.
        other => return Err(fault(format!("`{other:?}` is written only through its own typed step"))),
    };
    // What the instruction leaves, held to the machine's bound: every
    // wrapper an instruction adds (`Resource`'s and `ReadValue`'s `some`)
    // is counted here, where it is made.
    if let Some(ty) = given {
        measured(program, &ty)?;
        stack.push(ty);
    }
    Ok(())
}

/// What a router instruction takes and gives (`primer-plan`'s `RouterOp`).
fn router(op: &RouterOp, stack: &mut Vec<Ty>) -> Result<Option<Ty>, Untyped> {
    let name = op.name();
    Ok(Some(match op {
        RouterOp::New => Ty::Router,
        RouterOp::Path { count, .. } => {
            for _ in 0..*count { // unmetered: at most MAX_ROUTE_PARAMS
                each_is(&[pop(stack, name)?], &[&Ty::Text], name)?;
            }
            Ty::Place
        }
        RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open => {
            let place = pop(stack, name)?;
            let router = pop(stack, name)?;
            each_is(&[router, place], &[&Ty::Router, &Ty::Place], name)?;
            Ty::Router
        }
        RouterOp::Back | RouterOp::Empty | RouterOp::Top | RouterOp::Depth => {
            each_is(&[pop(stack, name)?], &[&Ty::Router], name)?;
            match op {
                RouterOp::Top => Ty::Optional(Box::new(Ty::Entry)),
                RouterOp::Depth => Ty::Number,
                _ => Ty::Router,
            }
        }
        RouterOp::EntryId | RouterOp::EntryRoute | RouterOp::EntryParam(_) | RouterOp::EntryPresented | RouterOp::Query(_) => {
            // An entry's `params` is the entry, as the plan holds it.
            let entry = match pop(stack, name)? {
                Ty::Params => Ty::Entry,
                other => other,
            };
            each_is(&[entry], &[&Ty::Entry], name)?;
            match op {
                RouterOp::EntryId => Ty::Number,
                RouterOp::EntryPresented => Ty::Boolean,
                _ => Ty::Text,
            }
        }
    }))
}

/// What the machine's arithmetic gives two operands (`arith.rs`).
fn arithmetic(instr: &Instr, left: Ty, right: Ty) -> Result<Ty, Untyped> {
    let given = match (instr, &left, &right) {
        (_, Ty::Number, Ty::Number) => Some(Ty::Number),
        (Instr::Add | Instr::Subtract, Ty::Duration, Ty::Duration) => Some(Ty::Duration),
        (Instr::Add, Ty::Moment, Ty::Duration) | (Instr::Add, Ty::Duration, Ty::Moment) => Some(Ty::Moment),
        (Instr::Subtract, Ty::Moment, Ty::Duration) => Some(Ty::Moment),
        (Instr::Subtract, Ty::Moment, Ty::Moment) => Some(Ty::Duration),
        _ => None,
    };
    given.ok_or_else(|| {
        let (operator, takes) = match instr {
            Instr::Add => (Operator::Add, "two numbers, two lengths of time, or a moment and a length of time"),
            Instr::Subtract => (Operator::Subtract, "two numbers, two lengths of time, a moment less a length of time, or two moments"),
            Instr::Multiply => (Operator::Multiply, "two numbers"),
            Instr::Divide => (Operator::Divide, "two numbers"),
            _ => (Operator::Remainder, "two numbers"),
        };
        no_instruction(words::spelled(operator), takes, vec![left, right])
    })
}
