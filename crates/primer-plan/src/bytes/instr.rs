//! The code pool: each instruction is its tag, one byte, then what its
//! case carries. The tags of [`Instr`], [`RouterOp`] and [`EnvField`] are
//! written here by hand; [`FactRef`]'s are in `codes.rs`. A `call`
//! carries a built-in's number as it is (`Builtin::number`).
//!
//! An instruction's numbers are written as they are. Whether one names a
//! row that exists, a built-in that exists, or (for `number`) a finite
//! number is the loader's question: the form carries any.

use super::{BytesError, R, TagTable, W, codes, read_id, write_id};
use crate::instr::{EnvField, Instr, RouterOp, TextStyle};
use crate::known::FactRef;

/// The fewest bytes an instruction takes: its tag.
pub(super) const INSTR_BYTES: usize = 1;

/// The tags of [`Instr`]'s cases. Tag 8 is retired and read as unknown.
mod tag {
    pub(super) const NUMBER: u8 = 1;
    pub(super) const BOOL: u8 = 2;
    pub(super) const TEXT: u8 = 3;
    pub(super) const NONE: u8 = 4;
    pub(super) const DURATION: u8 = 5;
    pub(super) const MOMENT: u8 = 6;
    pub(super) const CONST: u8 = 7;
    pub(super) const SOME: u8 = 9;
    pub(super) const RECORD: u8 = 10;
    pub(super) const LIST: u8 = 11;
    pub(super) const SLOT: u8 = 12;
    pub(super) const DERIVE: u8 = 13;
    pub(super) const MUTATION: u8 = 14;
    pub(super) const MUTATION_PENDING: u8 = 15;
    pub(super) const MUTATION_FAILED: u8 = 16;
    pub(super) const MUTATION_FAILURE: u8 = 17;
    pub(super) const READ_VALUE: u8 = 18;
    pub(super) const READ_PENDING: u8 = 19;
    pub(super) const READ_FAILED: u8 = 20;
    pub(super) const READ_FAILURE: u8 = 21;
    pub(super) const READ_CURRENT: u8 = 22;
    pub(super) const PARAM: u8 = 23;
    pub(super) const OWN: u8 = 24;
    pub(super) const PROP: u8 = 25;
    pub(super) const LOCAL: u8 = 26;
    pub(super) const SET_LOCAL: u8 = 27;
    pub(super) const FIELD: u8 = 28;
    pub(super) const ITEM: u8 = 29;
    pub(super) const ADD: u8 = 30;
    pub(super) const SUBTRACT: u8 = 31;
    pub(super) const MULTIPLY: u8 = 32;
    pub(super) const DIVIDE: u8 = 33;
    pub(super) const REMAINDER: u8 = 34;
    pub(super) const NEGATE: u8 = 35;
    pub(super) const EQUAL: u8 = 36;
    pub(super) const NOT_EQUAL: u8 = 37;
    pub(super) const LESS: u8 = 38;
    pub(super) const LESS_OR_EQUAL: u8 = 39;
    pub(super) const GREATER: u8 = 40;
    pub(super) const GREATER_OR_EQUAL: u8 = 41;
    pub(super) const NOT: u8 = 42;
    pub(super) const CONCAT: u8 = 43;
    pub(super) const JUMP: u8 = 44;
    pub(super) const JUMP_IF_FALSE: u8 = 45;
    pub(super) const JUMP_IF_NONE: u8 = 46;
    pub(super) const UNWRAP: u8 = 47;
    pub(super) const RETURN: u8 = 48;
    pub(super) const MAP: u8 = 49;
    pub(super) const FILTER: u8 = 50;
    pub(super) const END_REGION: u8 = 51;
    pub(super) const CALL: u8 = 52;
    pub(super) const ROUTER: u8 = 53;
    pub(super) const STORE_SLOT: u8 = 54;
    pub(super) const STORE_OWN: u8 = 55;
    pub(super) const GO: u8 = 56;
    pub(super) const BACK: u8 = 57;
    pub(super) const DISMISS: u8 = 58;
    pub(super) const EXIT: u8 = 59;
    pub(super) const ANSWER: u8 = 60;
    pub(super) const SEND: u8 = 61;
    pub(super) const SEND_INTO: u8 = 62;
    pub(super) const CLEAR_MUTATION: u8 = 63;
    pub(super) const REFRESH: u8 = 64;
    pub(super) const CALL_PROP: u8 = 65;
    pub(super) const FIRE: u8 = 66;
    pub(super) const NOW: u8 = 67;
    pub(super) const HERE: u8 = 68;
    pub(super) const CLEAR: u8 = 69;
    pub(super) const RESOURCE: u8 = 70;
    pub(super) const RESOURCE_STATE: u8 = 71;
    pub(super) const FACT: u8 = 72;
    pub(super) const SINCE: u8 = 73;
    pub(super) const SINCE_FACT: u8 = 74;
    pub(super) const ENV: u8 = 75;
    pub(super) const VALID: u8 = 76;
    pub(super) const PROBLEM: u8 = 77;
    pub(super) const HAPTIC: u8 = 78;
}

/// The tags of [`RouterOp`]'s cases.
mod router_tag {
    pub(super) const NEW: u8 = 1;
    pub(super) const PATH: u8 = 2;
    pub(super) const PUSH: u8 = 3;
    pub(super) const BACK: u8 = 4;
    pub(super) const EMPTY: u8 = 5;
    pub(super) const REPLACE: u8 = 6;
    pub(super) const GO: u8 = 7;
    pub(super) const TOP: u8 = 8;
    pub(super) const DEPTH: u8 = 9;
    pub(super) const ENTRY_ID: u8 = 10;
    pub(super) const ENTRY_ROUTE: u8 = 11;
    pub(super) const ENTRY_PARAM: u8 = 12;
    pub(super) const OPEN: u8 = 13;
    pub(super) const QUERY: u8 = 14;
}

/// An instruction: its tag, then what its case carries.
pub(super) fn write_instr(w: &mut W, instr: &Instr) {
    // A new case? Give it a tag above, write it here and read it below, then see README.md in this folder.
    match *instr {
        Instr::Number(number) => {
            w.u8(tag::NUMBER);
            w.float(number);
        }
        Instr::Bool(yes) => {
            w.u8(tag::BOOL);
            w.flag(yes);
        }
        Instr::Text(text) => {
            w.u8(tag::TEXT);
            write_id(w, text);
        }
        Instr::None => w.u8(tag::NONE),
        Instr::Duration(ms) => {
            w.u8(tag::DURATION);
            w.i64(ms);
        }
        Instr::Moment(ms) => {
            w.u8(tag::MOMENT);
            w.i64(ms);
        }
        Instr::Const(data) => {
            w.u8(tag::CONST);
            write_id(w, data);
        }
        Instr::Some => w.u8(tag::SOME),
        Instr::Record(count) => {
            w.u8(tag::RECORD);
            w.u16(count);
        }
        Instr::List(count) => {
            w.u8(tag::LIST);
            w.u16(count);
        }
        Instr::Slot(slot) => {
            w.u8(tag::SLOT);
            write_id(w, slot);
        }
        Instr::Derive(derive) => {
            w.u8(tag::DERIVE);
            write_id(w, derive);
        }
        Instr::Mutation(mutation) => {
            w.u8(tag::MUTATION);
            write_id(w, mutation);
        }
        Instr::MutationPending(mutation) => {
            w.u8(tag::MUTATION_PENDING);
            write_id(w, mutation);
        }
        Instr::MutationFailed(mutation) => {
            w.u8(tag::MUTATION_FAILED);
            write_id(w, mutation);
        }
        Instr::MutationFailure { mutation, ty } => {
            w.u8(tag::MUTATION_FAILURE);
            write_id(w, mutation);
            write_id(w, ty);
        }
        Instr::ReadValue(read) => {
            w.u8(tag::READ_VALUE);
            write_id(w, read);
        }
        Instr::ReadPending(read) => {
            w.u8(tag::READ_PENDING);
            write_id(w, read);
        }
        Instr::ReadFailed(read) => {
            w.u8(tag::READ_FAILED);
            write_id(w, read);
        }
        Instr::ReadFailure { read, ty } => {
            w.u8(tag::READ_FAILURE);
            write_id(w, read);
            write_id(w, ty);
        }
        Instr::ReadCurrent(read) => {
            w.u8(tag::READ_CURRENT);
            write_id(w, read);
        }
        Instr::Param(position) => {
            w.u8(tag::PARAM);
            w.u16(position);
        }
        Instr::Own(position) => {
            w.u8(tag::OWN);
            w.u16(position);
        }
        Instr::Prop(position) => {
            w.u8(tag::PROP);
            w.u16(position);
        }
        Instr::Local(local) => {
            w.u8(tag::LOCAL);
            w.u16(local);
        }
        Instr::SetLocal(local) => {
            w.u8(tag::SET_LOCAL);
            w.u16(local);
        }
        Instr::Field(position) => {
            w.u8(tag::FIELD);
            w.u16(position);
        }
        Instr::Item => w.u8(tag::ITEM),
        Instr::Valid(ty) => {
            w.u8(tag::VALID);
            write_id(w, ty);
        }
        Instr::Problem(field) => {
            w.u8(tag::PROBLEM);
            write_id(w, field);
        }
        Instr::Add => w.u8(tag::ADD),
        Instr::Subtract => w.u8(tag::SUBTRACT),
        Instr::Multiply => w.u8(tag::MULTIPLY),
        Instr::Divide => w.u8(tag::DIVIDE),
        Instr::Remainder => w.u8(tag::REMAINDER),
        Instr::Negate => w.u8(tag::NEGATE),
        Instr::Equal => w.u8(tag::EQUAL),
        Instr::NotEqual => w.u8(tag::NOT_EQUAL),
        Instr::Less => w.u8(tag::LESS),
        Instr::LessOrEqual => w.u8(tag::LESS_OR_EQUAL),
        Instr::Greater => w.u8(tag::GREATER),
        Instr::GreaterOrEqual => w.u8(tag::GREATER_OR_EQUAL),
        Instr::Not => w.u8(tag::NOT),
        Instr::Concat => w.u8(tag::CONCAT),
        Instr::Jump(offset) => {
            w.u8(tag::JUMP);
            w.u32(offset);
        }
        Instr::JumpIfFalse(offset) => {
            w.u8(tag::JUMP_IF_FALSE);
            w.u32(offset);
        }
        Instr::JumpIfNone(offset) => {
            w.u8(tag::JUMP_IF_NONE);
            w.u32(offset);
        }
        Instr::Unwrap => w.u8(tag::UNWRAP),
        Instr::Return => w.u8(tag::RETURN),
        Instr::Map { item, len } => {
            w.u8(tag::MAP);
            w.u16(item);
            w.u32(len);
        }
        Instr::Filter { item, len } => {
            w.u8(tag::FILTER);
            w.u16(item);
            w.u32(len);
        }
        Instr::EndRegion => w.u8(tag::END_REGION),
        Instr::Call(number) => {
            w.u8(tag::CALL);
            w.u16(number);
        }
        Instr::Router(op) => {
            w.u8(tag::ROUTER);
            write_router_op(w, op);
        }
        Instr::StoreSlot(slot) => {
            w.u8(tag::STORE_SLOT);
            write_id(w, slot);
        }
        Instr::StoreOwn(position) => {
            w.u8(tag::STORE_OWN);
            w.u16(position);
        }
        Instr::Go { route, replace } => {
            w.u8(tag::GO);
            write_id(w, route);
            w.flag(replace);
        }
        Instr::Back => w.u8(tag::BACK),
        Instr::Dismiss => w.u8(tag::DISMISS),
        Instr::Exit => w.u8(tag::EXIT),
        Instr::Answer => w.u8(tag::ANSWER),
        Instr::Send(ext) => {
            w.u8(tag::SEND);
            write_id(w, ext);
        }
        Instr::SendInto { ext, mutation } => {
            w.u8(tag::SEND_INTO);
            write_id(w, ext);
            write_id(w, mutation);
        }
        Instr::ClearMutation(mutation) => {
            w.u8(tag::CLEAR_MUTATION);
            write_id(w, mutation);
        }
        Instr::Refresh(read) => {
            w.u8(tag::REFRESH);
            write_id(w, read);
        }
        Instr::CallProp(position) => {
            w.u8(tag::CALL_PROP);
            w.u16(position);
        }
        Instr::Fire { object, trigger } => {
            w.u8(tag::FIRE);
            write_id(w, object);
            write_id(w, trigger);
        }
        Instr::Haptic { has_intensity } => {
            w.u8(tag::HAPTIC);
            w.flag(has_intensity);
        }
        Instr::Now => w.u8(tag::NOW),
        Instr::Here => w.u8(tag::HERE),
        Instr::Clear => w.u8(tag::CLEAR),
        Instr::Resource(resource) => {
            w.u8(tag::RESOURCE);
            write_id(w, resource);
        }
        Instr::ResourceState { resource, ty } => {
            w.u8(tag::RESOURCE_STATE);
            write_id(w, resource);
            write_id(w, ty);
        }
        Instr::Fact(fact) => {
            w.u8(tag::FACT);
            write_id(w, fact);
        }
        Instr::Since => w.u8(tag::SINCE),
        Instr::SinceFact(fact) => {
            w.u8(tag::SINCE_FACT);
            write_fact_ref(w, fact);
        }
        Instr::Env(field) => {
            w.u8(tag::ENV);
            w.u8(env_field(field));
        }
    }
}

pub(super) fn read_instr(r: &mut R<'_>, format_version: u16) -> Result<Instr, BytesError> {
    Ok(match r.u8()? {
        tag::NUMBER => Instr::Number(r.float()?),
        tag::BOOL => Instr::Bool(r.flag()?),
        tag::TEXT => Instr::Text(read_id(r)?),
        tag::NONE => Instr::None,
        tag::DURATION => Instr::Duration(r.i64()?),
        tag::MOMENT => Instr::Moment(r.i64()?),
        tag::CONST => Instr::Const(read_id(r)?),
        tag::SOME => Instr::Some,
        tag::RECORD => Instr::Record(r.u16()?),
        tag::LIST => Instr::List(r.u16()?),
        tag::SLOT => Instr::Slot(read_id(r)?),
        tag::DERIVE => Instr::Derive(read_id(r)?),
        tag::MUTATION => Instr::Mutation(read_id(r)?),
        tag::MUTATION_PENDING => Instr::MutationPending(read_id(r)?),
        tag::MUTATION_FAILED => Instr::MutationFailed(read_id(r)?),
        tag::MUTATION_FAILURE => {
            let mutation = read_id(r)?;
            let ty = read_id(r)?;
            Instr::MutationFailure { mutation, ty }
        }
        tag::READ_VALUE => Instr::ReadValue(read_id(r)?),
        tag::READ_PENDING => Instr::ReadPending(read_id(r)?),
        tag::READ_FAILED => Instr::ReadFailed(read_id(r)?),
        tag::READ_FAILURE => {
            let read = read_id(r)?;
            let ty = read_id(r)?;
            Instr::ReadFailure { read, ty }
        }
        tag::READ_CURRENT => Instr::ReadCurrent(read_id(r)?),
        tag::PARAM => Instr::Param(r.u16()?),
        tag::OWN => Instr::Own(r.u16()?),
        tag::PROP => Instr::Prop(r.u16()?),
        tag::LOCAL => Instr::Local(r.u16()?),
        tag::SET_LOCAL => Instr::SetLocal(r.u16()?),
        tag::FIELD => Instr::Field(r.u16()?),
        tag::ITEM => Instr::Item,
        tag::VALID => Instr::Valid(read_id(r)?),
        tag::PROBLEM => Instr::Problem(read_id(r)?),
        tag::ADD => Instr::Add,
        tag::SUBTRACT => Instr::Subtract,
        tag::MULTIPLY => Instr::Multiply,
        tag::DIVIDE => Instr::Divide,
        tag::REMAINDER => Instr::Remainder,
        tag::NEGATE => Instr::Negate,
        tag::EQUAL => Instr::Equal,
        tag::NOT_EQUAL => Instr::NotEqual,
        tag::LESS => Instr::Less,
        tag::LESS_OR_EQUAL => Instr::LessOrEqual,
        tag::GREATER => Instr::Greater,
        tag::GREATER_OR_EQUAL => Instr::GreaterOrEqual,
        tag::NOT => Instr::Not,
        tag::CONCAT => Instr::Concat,
        tag::JUMP => Instr::Jump(r.u32()?),
        tag::JUMP_IF_FALSE => Instr::JumpIfFalse(r.u32()?),
        tag::JUMP_IF_NONE => Instr::JumpIfNone(r.u32()?),
        tag::UNWRAP => Instr::Unwrap,
        tag::RETURN => Instr::Return,
        tag::MAP => {
            let item = r.u16()?;
            let len = r.u32()?;
            Instr::Map { item, len }
        }
        tag::FILTER => {
            let item = r.u16()?;
            let len = r.u32()?;
            Instr::Filter { item, len }
        }
        tag::END_REGION => Instr::EndRegion,
        tag::CALL => Instr::Call(r.u16()?),
        tag::ROUTER => Instr::Router(read_router_op(r)?),
        tag::STORE_SLOT => Instr::StoreSlot(read_id(r)?),
        tag::STORE_OWN => Instr::StoreOwn(r.u16()?),
        tag::GO => {
            let route = read_id(r)?;
            let replace = r.flag()?;
            Instr::Go { route, replace }
        }
        tag::BACK => Instr::Back,
        tag::DISMISS => Instr::Dismiss,
        tag::EXIT => Instr::Exit,
        tag::ANSWER => Instr::Answer,
        tag::SEND => Instr::Send(read_id(r)?),
        tag::SEND_INTO => {
            let ext = read_id(r)?;
            let mutation = read_id(r)?;
            Instr::SendInto { ext, mutation }
        }
        tag::CLEAR_MUTATION => Instr::ClearMutation(read_id(r)?),
        tag::REFRESH => Instr::Refresh(read_id(r)?),
        tag::CALL_PROP => Instr::CallProp(r.u16()?),
        tag::FIRE => {
            let object = read_id(r)?;
            let trigger = read_id(r)?;
            Instr::Fire { object, trigger }
        }
        tag::HAPTIC => {
            if format_version < 34 {
                return Err(codes::unknown(TagTable::Instr, tag::HAPTIC));
            }
            Instr::Haptic {
                has_intensity: r.flag()?,
            }
        }
        tag::NOW => Instr::Now,
        tag::HERE => Instr::Here,
        tag::CLEAR => Instr::Clear,
        tag::RESOURCE => Instr::Resource(read_id(r)?),
        tag::RESOURCE_STATE => {
            let resource = read_id(r)?;
            let ty = read_id(r)?;
            Instr::ResourceState { resource, ty }
        }
        tag::FACT => Instr::Fact(read_id(r)?),
        tag::SINCE => Instr::Since,
        tag::SINCE_FACT => Instr::SinceFact(read_fact_ref(r)?),
        tag::ENV => Instr::Env(env_field_of(r.u8()?, format_version)?),
        found => return Err(codes::unknown(TagTable::Instr, found)),
    })
}

/// One of the router's functions: its tag, then what it carries.
fn write_router_op(w: &mut W, op: RouterOp) {
    // A new case? Give it a tag above, write it here and read it below, then see README.md in this folder.
    match op {
        RouterOp::New => w.u8(router_tag::NEW),
        RouterOp::Path { route, count } => {
            w.u8(router_tag::PATH);
            write_id(w, route);
            w.u16(count);
        }
        RouterOp::Push => w.u8(router_tag::PUSH),
        RouterOp::Back => w.u8(router_tag::BACK),
        RouterOp::Empty => w.u8(router_tag::EMPTY),
        RouterOp::Replace => w.u8(router_tag::REPLACE),
        RouterOp::Go => w.u8(router_tag::GO),
        RouterOp::Open => w.u8(router_tag::OPEN),
        RouterOp::Top => w.u8(router_tag::TOP),
        RouterOp::Depth => w.u8(router_tag::DEPTH),
        RouterOp::EntryId => w.u8(router_tag::ENTRY_ID),
        RouterOp::EntryRoute => w.u8(router_tag::ENTRY_ROUTE),
        RouterOp::EntryParam(position) => {
            w.u8(router_tag::ENTRY_PARAM);
            w.u16(position);
        }
        RouterOp::Query(name) => {
            w.u8(router_tag::QUERY);
            write_id(w, name);
        }
    }
}

fn read_router_op(r: &mut R<'_>) -> Result<RouterOp, BytesError> {
    Ok(match r.u8()? {
        router_tag::NEW => RouterOp::New,
        router_tag::PATH => {
            let route = read_id(r)?;
            let count = r.u16()?;
            RouterOp::Path { route, count }
        }
        router_tag::PUSH => RouterOp::Push,
        router_tag::BACK => RouterOp::Back,
        router_tag::EMPTY => RouterOp::Empty,
        router_tag::REPLACE => RouterOp::Replace,
        router_tag::GO => RouterOp::Go,
        router_tag::OPEN => RouterOp::Open,
        router_tag::TOP => RouterOp::Top,
        router_tag::DEPTH => RouterOp::Depth,
        router_tag::ENTRY_ID => RouterOp::EntryId,
        router_tag::ENTRY_ROUTE => RouterOp::EntryRoute,
        router_tag::ENTRY_PARAM => RouterOp::EntryParam(r.u16()?),
        router_tag::QUERY => RouterOp::Query(read_id(r)?),
        found => return Err(codes::unknown(TagTable::RouterOp, found)),
    })
}

/// The number of the first text style's size: each style's follows in
/// [`TextStyle::ALL`]'s order.
const STYLE_SIZES: u8 = 9;
/// The number of the first text style's weight, after the last size.
const STYLE_WEIGHTS: u8 = 20;
/// The number of the last text style's weight.
const LAST_STYLE_WEIGHT: u8 = 30;
/// The number of whether the host places the platform's controls, after
/// the last style's weight.
const PLATFORM_CONTROLS: u8 = 31;
/// The number of the person's locale tag, after `platform-controls`.
const LOCALE: u8 = 32;
/// The number of the client platform string, after `locale`.
const PLATFORM: u8 = 33;
/// The number of the live soft keyboard inset height, after `platform`.
const KEYBOARD_INSET_HEIGHT: u8 = 34;
/// The number of `max(safe-area-inset-bottom, keyboard-inset-height)`, after `keyboard-inset-height`.
const BOTTOM_INSET: u8 = 35;

/// A field of the environment's number.
fn env_field(field: EnvField) -> u8 {
    // A new case? Give it a number here and below, then see README.md in this folder.
    match field {
        EnvField::Dark => 1,
        EnvField::TextSize => 2,
        EnvField::InsetTop => 3,
        EnvField::InsetRight => 4,
        EnvField::InsetBottom => 5,
        EnvField::InsetLeft => 6,
        EnvField::Width => 7,
        EnvField::Height => 8,
        EnvField::StyleSize(style) => STYLE_SIZES.saturating_add(style_number(style)),
        EnvField::StyleWeight(style) => STYLE_WEIGHTS.saturating_add(style_number(style)),
        EnvField::PlatformControls => PLATFORM_CONTROLS,
        EnvField::Locale => LOCALE,
        EnvField::Platform => PLATFORM,
        EnvField::KeyboardInsetHeight => KEYBOARD_INSET_HEIGHT,
        EnvField::BottomInset => BOTTOM_INSET,
    }
}

fn env_field_of(number: u8, format_version: u16) -> Result<EnvField, BytesError> {
    let style = |first: u8| number.checked_sub(first).and_then(|at| TextStyle::at(usize::from(at)));
    let field = match number {
        1 => Some(EnvField::Dark),
        2 => Some(EnvField::TextSize),
        3 => Some(EnvField::InsetTop),
        4 => Some(EnvField::InsetRight),
        5 => Some(EnvField::InsetBottom),
        6 => Some(EnvField::InsetLeft),
        7 => Some(EnvField::Width),
        8 => Some(EnvField::Height),
        STYLE_SIZES..STYLE_WEIGHTS => style(STYLE_SIZES).map(EnvField::StyleSize),
        STYLE_WEIGHTS..=LAST_STYLE_WEIGHT => style(STYLE_WEIGHTS).map(EnvField::StyleWeight),
        PLATFORM_CONTROLS => Some(EnvField::PlatformControls),
        LOCALE => Some(EnvField::Locale),
        PLATFORM => Some(EnvField::Platform),
        KEYBOARD_INSET_HEIGHT if format_version >= 35 => Some(EnvField::KeyboardInsetHeight),
        BOTTOM_INSET if format_version >= 35 => Some(EnvField::BottomInset),
        _ => None,
    };
    field.ok_or_else(|| codes::unknown(TagTable::EnvField, number))
}

/// A text style's place among the styles' numbers: its position in
/// [`TextStyle::ALL`], which the form fixes.
fn style_number(style: TextStyle) -> u8 {
    // A new case? It takes the number after the last, and every weight's number moves: see README.md in this folder.
    match style {
        TextStyle::LargeTitle => 0,
        TextStyle::Title1 => 1,
        TextStyle::Title2 => 2,
        TextStyle::Title3 => 3,
        TextStyle::Headline => 4,
        TextStyle::Body => 5,
        TextStyle::Callout => 6,
        TextStyle::Subheadline => 7,
        TextStyle::Footnote => 8,
        TextStyle::Caption1 => 9,
        TextStyle::Caption2 => 10,
    }
}

/// Which fact `since` reads: its case's number, then the row it names.
fn write_fact_ref(w: &mut W, fact: FactRef) {
    // A new case? Give it a number in codes.rs, write it here and read it below, then see README.md in this folder.
    match fact {
        FactRef::Here => w.u8(codes::fact_ref::HERE),
        FactRef::Clear => w.u8(codes::fact_ref::CLEAR),
        FactRef::Host(fact) => {
            w.u8(codes::fact_ref::HOST);
            write_id(w, fact);
        }
        FactRef::Derive(derive) => {
            w.u8(codes::fact_ref::DERIVE);
            write_id(w, derive);
        }
    }
}

fn read_fact_ref(r: &mut R<'_>) -> Result<FactRef, BytesError> {
    Ok(match r.u8()? {
        codes::fact_ref::HERE => FactRef::Here,
        codes::fact_ref::CLEAR => FactRef::Clear,
        codes::fact_ref::HOST => FactRef::Host(read_id(r)?),
        codes::fact_ref::DERIVE => FactRef::Derive(read_id(r)?),
        found => return Err(codes::unknown(TagTable::FactRef, found)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instr::Builtin;

    #[test]
    fn the_environment_goes_both_ways() {
        for field in EnvField::ALL {
            assert_eq!(env_field_of(env_field(field), crate::PLAN_FORMAT_VERSION).ok(), Some(field));
        }
        let known = (0..=u8::MAX).filter(|n| env_field_of(*n, crate::PLAN_FORMAT_VERSION).is_ok()).count();
        assert_eq!(known, EnvField::ALL.len());
        assert_eq!(env_field(EnvField::StyleWeight(TextStyle::Caption2)), LAST_STYLE_WEIGHT, "the last style's number");
        assert_eq!(env_field(EnvField::PlatformControls), LAST_STYLE_WEIGHT.saturating_add(1), "platform controls follows the styles");
        assert_eq!(env_field(EnvField::Locale), 32, "locale tag");
        assert_eq!(env_field(EnvField::Platform), 33, "platform tag");
        assert_eq!(env_field(EnvField::KeyboardInsetHeight), 34, "keyboard inset height tag");
        assert_eq!(env_field(EnvField::BottomInset), 35, "bottom inset tag");
        assert!(env_field_of(34, 34).is_err(), "v34 must reject KeyboardInsetHeight");
        assert!(env_field_of(35, 34).is_err(), "v34 must reject BottomInset");
    }

    /// A style's number is its place in the list the form fixes, so each
    /// style's size and weight fall in their own ranges.
    #[test]
    fn a_style_s_number_is_its_place() {
        for (at, style) in TextStyle::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(style_number(style)), at);
            assert_eq!(style.index(), at);
        }
        assert_eq!(usize::from(STYLE_WEIGHTS.saturating_sub(STYLE_SIZES)), TextStyle::ALL.len());
    }

    /// The number a `call` carries for each built-in, as the form's doc
    /// lists them. A `call` carries its number as it is; a new built-in
    /// fails to compile here until it is given its number in this table and
    /// in the doc of `mod.rs`.
    fn builtin(builtin: Builtin) -> u16 {
        // A new case? Give it its number here and in mod.rs's table, then see README.md in this folder.
        match builtin {
            Builtin::Length => 0,
            Builtin::Abs => 1,
            Builtin::NumberText => 2,
        }
    }

    /// The form's table of built-ins is the machine's.
    #[test]
    fn the_built_ins_are_the_machines_numbers() {
        for each in Builtin::ALL {
            assert_eq!(builtin(each), each.number(), "{each:?}");
        }
    }
}
