//! The emitter: from a [`Checked`] program to a plan, through the plan
//! format's builder ([`primer_plan::Builder`]) and its loader.
//!
//! **What it writes.** The program's root is the record: each `state` a
//! slot and each `derive` a derive row, in the order the checker gives,
//! each its starting value or its body as code. Each other component gets
//! its props, its own state, its own actions and its view: an object for
//! each element the plan writes about, and its bindings, handlers and
//! regions, a component used in it an instance of its own ([`view`]). Each route of
//! the root's stack is a route of the plan's stack, and what its row
//! gives each prop a fill. Each root action is an action, with the home
//! the checker worked out, and each request written where it runs later
//! (`close=exit`) is an action of its own, made
//! once for each request, by its structure with every name resolved
//! ([`identity`]), and the values it takes, and labelled by the request
//! as written ([`Emit::request_name`]). Then the tasks, and the `on`
//! lines, a row each in the order written.
//! An extern, a send, a type and each row of what the host answers
//! ([`known`]) is made the first time something needs it.
//!
//! **What is worked out in place.** A `derive` outside any component that
//! the root's code reads is a derive row of the record, made the first
//! time it is read ([`Emit::fact_row`]), so a chain of them is written
//! once however many read it. Where there is no record (a slot's starting
//! value) or in a component's own code,
//! which has no derive rows, it is worked out where it is read, as are a
//! function with a body, another action run on a line, a component's
//! derive, and a root derive read where there is no record yet: the plan
//! has no row for them.
//!
//! **What is refused.** What the checker lets through but the plan cannot
//! hold is refused where it is written, with an id of its own (each one
//! marked PROPOSED in [`crate::refusals`]). What should never happen is
//! a fault of the compiler's own ([`crate::refusals::Fault`]), never a
//! refusal.
//!
//! **Every instruction typed.** Every instruction is written through
//! [`code::Code`], which works out the plan type of what it leaves on the
//! stack exactly as the machine computes it ([`typing`]): an instruction
//! the machine would not take is never written. Where a value comes in a
//! shape the machine gives but the language does not (an item of a list
//! of optionals comes as an optional inside another), the emitter writes
//! the instructions that make it the language's; where no sequence of
//! instructions does what the checker accepts, the program is refused
//! (`plan.no_instruction`). What each value written leaves is held to the
//! type the checker gave it in one place ([`Emit::gives`]), and what each
//! row's body leaves to the row's type ([`Emit::finished`]); a
//! disagreement is a fault.
//!
//! **Every run inside the machine's rules.** What the machine holds over
//! a whole run of a body, not one instruction, is followed by
//! [`code::Code`] path by path as the body is written, after every action
//! run in place on a line is written into it: one small state for each
//! place in the code (the stack's types, the locals set, five counts),
//! joined where paths meet at a label, so the work is linear in the code
//! and no path is listed. The plan's jumps only go forward, so each label
//! is joined once, before it is placed. The rules:
//!
//! - One call of an action prop in one run of a component's action (the
//!   machine's `OwnStores.call`); the second, on any path, is refused at
//!   the line that makes it, or the line that runs in place the action
//!   that makes it (`action.per_run`).
//! - At most 64 requests (changes of the router, `exit`, sends into a
//!   mutation, sends), 256 sends, and 32 routes presented at once, counted
//!   from none, as the machine counts them over one run: past any is
//!   `limit.per_run`.
//! - A local is read only where every path has set it, and nothing is
//!   requested or called inside a `map` region: the emitter never writes
//!   otherwise, so either is a fault.
//! - A slot, or a component's own state, stored once on each path: the
//!   checker refuses the second (`action.written_twice`), counting the
//!   stores of the actions run in place; the emitter writes one store for
//!   each it took.
//!
//! The machine takes more lines after a change of the router or `exit`, stores
//! after a request, and any number of sends up to its limits:
//! requests are held, and applied in order once the action lands. Only
//! `action.written_twice` is stated for authors; the rest are the
//! machine's own.
//!
//! **What the machine can raise, and why a compiled plan does not.** Each
//! fault the machine raises while running a loaded plan, and what keeps a
//! plan the emitter writes from raising it ("data" is what depends on the
//! values at run time and is the machine's defined behavior, not a fault
//! of the plan: the Experience ends with that code, or the host is told):
//!
//! | Raised | Where | Why a compiled plan does not raise it |
//! | --- | --- | --- |
//! | `StackUnderflow`, `StackOverflow`, `BadJump`, `BadRegion`, `BadEnd`, `BadCode`, `NestingLimit`, `NotFinite` | evaluator | the loader: each body's depth on every path, jumps forward and inside their region, regions closed, nesting, constants finite |
//! | `BadIndex` (a row, a local, a field, an enum value) | evaluator | the loader: every index in range; fields and enum values also the typing layer's `Field` and `Enum` rows |
//! | `WrongKind` | evaluator, tasks, exits | the typing layer: every row ([`typing`]); a task's `when` and a view's `if` are each held to `boolean` ([`Emit::finished`]) |
//! | `UnwrapNone` | evaluator | the checker: an `Unwrap` is written only where the checker narrowed the value, and every read in one run sees the record as it was before it (stores are held); a view's `if` narrows nothing, as the machine works out every binding of an instance whether or not its object shows |
//! | `LocalUnset` | evaluator | a path rule: [`code::Code`] follows the locals set on every path |
//! | `StoreNotAllowed`, `NotInWrites` | evaluator | the loader: a store only in an action, of a slot in its writes |
//! | `StoredTwice`, `NotOwnSlot` (a second own store) | evaluator | the checker: `action.written_twice`, over the actions run in place |
//! | `DoesNotFit` | stores, a slot's start, a derive | the typing layer: `StoreSlot` and `StoreOwn` take the slot's type; a start and a derive leave their row's type ([`Emit::finished`]) |
//! | `RequestNotAllowed` (a request) | evaluator | the loader: requests only in an action's body, never in a region |
//! | `RequestNotAllowed` (an action prop) | evaluator | a path rule: the second call on a path is `action.per_run`; the checker keeps requests, calls and sends to the root (`flow.outside_root`), and the root has no props (`root.props`), so an action prop is called only in a component's action; none in a region (a path rule) |
//! | `RequestLimit`, `CallLimit`, `SendLimit`, `PresentedLimit` | evaluator, admission | a path rule (`limit.per_run`) for one run from a record with nothing presented, called or sent; data past that (what the record already holds, the size of what is sent) |
//! | `RequestDoesNotFit` | admission | the typing layer: a call's and a send's values are the declared ones; data for an answer's size, which is read inside a `some` and so may be one unit and one level less than a value may be |
//! | `KnownNotAllowed` | evaluator | the loader where there is no record (a slot's start); the emitter in a component's code (`component.reads_root`) |
//! | `TimeMisused` | time reads | the loader (`TimeMisused`, `TimeDropped`) |
//! | `NeedsClient` | admission | the loader: an action on the server neither presents nor sends into a mutation with a client send, and a mutation's `then` needs a client only where its sends are made there (`HomeNeedsClient`) |
//! | `BadArguments` | an action's arguments | the loader for handlers, a mutation's `then` and fills; data for what a host's event carries |
//! | `ValueLimit`, `MemoryLimit`, `StateLimit`, `StepLimit` | evaluator, stores | data: a value, the record or the work grows past its limit; the Experience ends with `action.check` |
//! | `ViewLimit` | views | data: the rows of a `for` and what they mount. A list written out on the `for` line with more than `MAX_ROWS` items is refused when checked (`limit.rows`); a list from data has no length until it runs, and one longer trips. A use is an instance under the one whose view holds it, and the loader refuses a plan whose uses nest deeper than `MAX_VIEW_DEPTH` or whose fixed part (every `for` empty) could hold more than `MAX_INSTANCES` instances; the rows of a `for` from data can pass it. The loader holds a component to 256 bindings and 64 regions, so one instance writes at most one set for each binding and a hide, a reset and a show for each region, 448 writes: a presented instance holding at most 146 instances in all writes under 65,536 in one batch, and a step of at most 32 presented ones under 131,072 while they hold 9 each. Past that it is data, and the Experience ends with `action.check`: no refusal counts a view's instances yet |
//! | `IdsRanOut` | views | data: each object an arm on the created route makes takes one id from a 64-bit counter its shown component keeps; past the counter's last id the Experience ends with `action.check` |
//! | `KeyNotExact` | views | the checker: a `for`'s key is a number, a boolean, a string, an enum value, a duration or a moment, and never optional (`for.key_kind`) |
//! | `DuplicateKey` | views | data: the keys an author's values give; two items of a `for`'s list with one key end the Experience with `action.check` when shown. Admission does not refuse a plan for it: a new record's values that have not arrived are all empty, so their keys repeat |
//! | `record.mismatch`, `record.full`, `plan.needs`, `plan.unreadable`, `engine.failed`, `engine.deadline`, `first_frame.deadline` | step | data: a record or an event that is not this plan's, a full record, what the host provides, the host's engine; each is that code |
//! | `action.check` | step | each trip above ends the Experience with it; a settle past its budget is data |
//!
//! **No key is printed text.** Each map the emitter keeps is keyed by
//! something that is the identity it stands for, or is only a check that
//! one name is given once:
//!
//! - `strings.known`: a text, by the text itself, to its row in the pool.
//! - `types.shared` and the enum and shape rows: a type by its structure,
//!   enums and shapes by their declaration's position.
//! - `hosts.rows`: what the host is asked, by [`known`]'s identity: a
//!   declaration's position, a field's name, a time, or a call's
//!   [`identity::Structure`].
//! - `hosts.names`, `host_names`: a name the host knows, to the one
//!   identity or declaration it was given; a second is refused
//!   (`host.one_name`), never merged. `host_names` holds sends with an
//!   answer type, told sends and the server program's entries together,
//!   and the server program's starts from the Experience plan's.
//! - `holders`: a name to its first two declarations in path order, which
//!   a `host.one_name` refusal names; made at the first such refusal, and
//!   never for a program with none.
//! - `later_by_key`: a request that runs later, by its
//!   [`identity::Structure`], then by the types it takes.
//! - `later_labels`: a label, to how many actions were given it, so each
//!   is given once.
//! - Everything else is a list by declaration position, or a code body's
//!   labels by their position.
//!
//! **Bounded.** The emitter walks the checked program, whose trees the
//! reader bounds, and works out in place what the checker has seen holds
//! no loop; how deep it goes into both is held to
//! [`MAX_EMIT_DEPTH`](crate::limits::MAX_EMIT_DEPTH). Every loop charges
//! the checker's meter ([`crate::check::meter`]) from a budget of its own,
//! worked out from the same bytes, and so do the builder's own searches:
//! it looks a name up by reading its whole string pool, a shared type by
//! reading its whole type table, and when it finishes it reads every fill
//! for each prop of each route, and every action whose home was set for
//! each action. Those searches grow as the square of what they search, so
//! a program with many names is refused as `limit.work` well below
//! the checker's limit. A plan the emitter writes is then checked as every
//! host checks it, by the machine's `load_plan`: the loader, whose work is
//! linear in the plan, then admission, whose work has its own fixed budget.
//!
//! **One unit pays for bounded work.** Each unit the meter charges pays
//! for work no larger than a fixed amount, so the work is linear in what
//! is charged. Whatever is not bounded by a limit is charged by its size
//! where it is copied or searched, and text is never copied for each use:
//!
//! - A text in code ([`code::Op::Text`]) is held by reference to the
//!   program, and copied once, into the string pool and the emitter's own
//!   index of it, the first time a body names it; each later use is a
//!   search of that index, charged by the text's length a level.
//! - A constant ([`code::Op::Const`]) is charged by its size where it is
//!   made (a text's bytes, [`Emit::fixed`]) and again where it is copied
//!   into the plan.
//! - A type ([`Ty`]) and a shape's, an extern's or an action's list of
//!   field types are borrowed from the checked program for each use; the
//!   one copy, a list's element made optional, is no more levels deep
//!   than [`MAX_VALUE_DEPTH`](primer_plan::limits::MAX_VALUE_DEPTH).
//! - Code worked out in place is written into the reader's own body, one
//!   op at a time, each charged as the node that writes it; no body is
//!   copied into another.
//! - What the host is asked ([`known`]) and a request that runs later are
//!   keyed by writing their structure once for each read, and named by
//!   writing their source text, each charged a unit a node and a unit a
//!   byte of each literal, and looked up in an ordered map charged by the
//!   key's or the name's length a level.
//! - A message is charged by its length.
//! - The emitter searches no list by comparing each item
//!   (`Vec::contains`, `position`): its indexes are ordered maps or are
//!   indexed by position. The builder's own searches are charged as said
//!   above.
//!
//! **A function.** The same program gives the same plan every time: every
//! walk is in the order of the checked program, and the maps it keeps are
//! only looked up or are ordered.

pub(super) mod animation_graph;
pub(crate) mod bound;
mod code;
pub mod engine_keys;
mod expr;
mod identity;
mod known;
pub(crate) mod look;
pub(crate) mod moves;
pub mod recording;
mod saved;
pub(crate) mod scene;
pub mod scene_addresses;
pub(crate) mod semantics;
mod slots;
mod steps;
pub(crate) mod test;
mod types;
mod typing;
mod view;

pub(crate) use view::uses as view_uses;

use std::cell::RefCell;
use std::rc::Rc;
use std::collections::BTreeMap;

use primer_plan::{
    ActionId, AnsweredBy, Builder, ComponentId, DeriveId, Emitter, ExternId, LoadError, On, Place, Plan, Problem,
    Provides, SceneNames, SlotId, StrId, Table, Tables, TaskId, TaskSchedule,
};

use crate::check::meter::{self, Meter, Work, WorkPhase};
use crate::hashed::HashMap;
use crate::checked::{
    ActionDecl, Argument, AttributeDecl, Checked, ComponentDecl, Content, DeriveDecl, ElementDecl, Expr, FieldDecl, FileId, Fill, Frequency, InputDecl,
    Key, Press, Request, Schedule, ShapeId, Shown, StateDecl, Step, StepsOf, TaskDecl, TestDecl, TestDoes, TestStepDecl, Ty, Typed, UseDecl, Value, ViewNode,
};
use crate::refusals::{self as ids, Faulted, Kind, Raised, Refused, Remedy, Seen, Spot, Stage, WHOLE_FILE, Written, shown};
use crate::syntax::{Pos, Side, Span};
use crate::warnings::{self, Warnings};
use crate::words;
use code::{Code, Done, Strings, scan};

/// The element of `nodes` with the `id`, in the component's own view: an
/// element and what it holds, and each side of an `if` and each case of a
/// `match`, never what a use or a `for` shows. Each view `if` or `match`
/// above it is pushed to `under`, outermost first: where it is written,
/// and the arm of its region the side or case is. The reader bounds how
/// deep a view goes, so the walk is as deep as that at most, and it visits
/// each node once.
fn control_in<'v>(meter: &Meter, nodes: &'v [ViewNode], id: &str, under: &mut Vec<(Span, u32)>) -> Option<&'v ElementDecl> {
    for node in meter.each(nodes) {
        if let Some(found) = control_at(meter, node, id, under) {
            return Some(found);
        }
    }
    None
}

/// `node` when it is the element with the `id`, else the element of its own
/// that is ([`control_in`]).
fn control_at<'v>(meter: &Meter, node: &'v ViewNode, id: &str, under: &mut Vec<(Span, u32)>) -> Option<&'v ElementDecl> {
    match node {
        ViewNode::Element(element) => {
            if element.id.as_ref().is_some_and(|named| named.text == id) {
                meter.charge(under.len());
                return Some(element);
            }
            control_in(meter, &element.children, id, under)
        }
        ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => None,
        ViewNode::If { span, then, otherwise, .. } => {
            for (side, arm) in [(Some(then), 0), (otherwise.as_ref(), 1)] { // unmetered: two sides
                let Some(side) = side else { continue };
                under.push((*span, arm));
                if let Some(found) = control_at(meter, side, id, under) {
                    return Some(found);
                }
                under.pop();
            }
            None
        }
        ViewNode::Match { span, cases, .. } => {
            for (arm, case) in meter.each(cases.iter().enumerate()) {
                under.push((*span, u32::try_from(arm).unwrap_or(u32::MAX)));
                if let Some(found) = control_at(meter, &case.shows, id, under) {
                    return Some(found);
                }
                under.pop();
            }
            None
        }
    }
}

/// Like [`control_in`], but also descends into `UseDecl::children` on the
/// unlowered component view so sheet `swipe=` controls placed inside passed
/// slot content still emit their `swipe_controls` row on the sheet component.
/// Only `if`/`match` guards belonging to the component itself (outside any
/// `UseDecl::children`) are recorded in `under`.
fn slot_control_in<'v>(meter: &Meter, nodes: &'v [ViewNode], id: &str, under: &mut Vec<(Span, u32)>, in_slot: bool) -> Option<&'v ElementDecl> {
    for node in meter.each(nodes) {
        if let Some(found) = slot_control_at(meter, node, id, under, in_slot) {
            return Some(found);
        }
    }
    None
}

fn slot_control_at<'v>(meter: &Meter, node: &'v ViewNode, id: &str, under: &mut Vec<(Span, u32)>, in_slot: bool) -> Option<&'v ElementDecl> {
    match node {
        ViewNode::Element(element) => {
            if in_slot && element.id.as_ref().is_some_and(|named| named.text == id) {
                meter.charge(under.len());
                return Some(element);
            }
            slot_control_in(meter, &element.children, id, under, in_slot)
        }
        ViewNode::Use(used) => slot_control_in(meter, &used.children, id, under, true),
        ViewNode::For(_) | ViewNode::Children { .. } => None,
        ViewNode::If { span, then, otherwise, .. } => {
            for (side, arm) in [(Some(then), 0), (otherwise.as_ref(), 1)] { // unmetered: two sides
                let Some(side) = side else { continue };
                if !in_slot {
                    under.push((*span, arm));
                }
                if let Some(found) = slot_control_at(meter, side, id, under, in_slot) {
                    return Some(found);
                }
                if !in_slot {
                    under.pop();
                }
            }
            None
        }
        ViewNode::Match { span, cases, .. } => {
            for (arm, case) in meter.each(cases.iter().enumerate()) {
                if !in_slot {
                    under.push((*span, u32::try_from(arm).unwrap_or(u32::MAX)));
                }
                if let Some(found) = slot_control_at(meter, &case.shows, id, under, in_slot) {
                    return Some(found);
                }
                if !in_slot {
                    under.pop();
                }
            }
            None
        }
    }
}

/// Finds a control with `id` inside a lowered synthetic slot-fill component
/// owned by `nodes` (either via `used.slot_fill` or `used.slot_target`),
/// recording outer `if`/`match` guards in `outer_under` and inner guards
/// inside the slot-fill component in `slot_under`.
fn lowered_slot_control<'p>(
    program: &'p Checked,
    meter: &Meter,
    nodes: &'p [ViewNode],
    id: &str,
    outer_under: &mut Vec<(Span, u32)>,
) -> Option<(usize, Vec<(Span, u32)>, &'p ElementDecl)> {
    for node in meter.each(nodes) {
        if let Some(found) = lowered_slot_control_at(program, meter, node, id, outer_under) {
            return Some(found);
        }
    }
    None
}

fn lowered_slot_control_at<'p>(
    program: &'p Checked,
    meter: &Meter,
    node: &'p ViewNode,
    id: &str,
    outer_under: &mut Vec<(Span, u32)>,
) -> Option<(usize, Vec<(Span, u32)>, &'p ElementDecl)> {
    match node {
        ViewNode::Element(element) => lowered_slot_control(program, meter, &element.children, id, outer_under),
        ViewNode::Use(used) => {
            if let Some(slot_comp) = used.slot_target.or_else(|| used.slot_fill.as_ref().map(|(c, _)| *c))
                && let Some(found) = find_control_in_slot_comp(program, meter, slot_comp.0, id, 0)
            {
                return Some(found);
            }
            for &(_, slot_comp) in meter.each(&used.named_slot_targets) {
                if let Some(found) = find_control_in_slot_comp(program, meter, slot_comp.0, id, 0) {
                    return Some(found);
                }
            }
            None
        }
        ViewNode::For(_) | ViewNode::Children { .. } => None,
        ViewNode::If { span, then, otherwise, .. } => {
            for (side, arm) in [(Some(then), 0), (otherwise.as_ref(), 1)] { // unmetered: two sides
                let Some(side) = side else { continue };
                outer_under.push((*span, arm));
                if let Some(found) = lowered_slot_control_at(program, meter, side, id, outer_under) {
                    return Some(found);
                }
                outer_under.pop();
            }
            None
        }
        ViewNode::Match { span, cases, .. } => {
            for (arm, case) in meter.each(cases.iter().enumerate()) {
                outer_under.push((*span, u32::try_from(arm).unwrap_or(u32::MAX)));
                if let Some(found) = lowered_slot_control_at(program, meter, &case.shows, id, outer_under) {
                    return Some(found);
                }
                outer_under.pop();
            }
            None
        }
    }
}

fn find_control_in_slot_comp<'p>(
    program: &'p Checked,
    meter: &Meter,
    comp_idx: usize,
    id: &str,
    depth: usize,
) -> Option<(usize, Vec<(Span, u32)>, &'p ElementDecl)> {
    meter.charge(depth.saturating_add(1));
    if depth > program.max_view_depth() as usize {
        return None;
    }
    let comp = program.components.get(comp_idx)?;
    let mut slot_under = Vec::new();
    if let Some(element) = control_in(meter, &comp.view, id, &mut slot_under) {
        return Some((comp_idx, slot_under, element));
    }
    // Check nested slot fills inside this slot fill's view.
    let mut stack: Vec<&'p ViewNode> = meter.each(&comp.view).collect();
    // unmetered: each node pushed once after being metered
    while let Some(node) = stack.pop() {
        match node {
            ViewNode::Element(el) => stack.extend(meter.each(&el.children)),
            ViewNode::Use(used) => {
                if let Some(nested_slot) = used.slot_target.or_else(|| used.slot_fill.as_ref().map(|(c, _)| *c))
                    && let Some(found) = find_control_in_slot_comp(program, meter, nested_slot.0, id, depth.saturating_add(1))
                {
                    return Some(found);
                }
                for &(_, nested_slot) in meter.each(&used.named_slot_targets) {
                    if let Some(found) = find_control_in_slot_comp(program, meter, nested_slot.0, id, depth.saturating_add(1)) {
                        return Some(found);
                    }
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push(then);
                if let Some(otherwise) = otherwise {
                    stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push(&case.shows);
                }
            }
            ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }
    None
}

/// What names a plan: the app, the Experience, and the version published.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header<'a> {
    pub app: &'a str,
    pub experience: &'a str,
    pub version: u32,
}

/// Checks a program ([`crate::check`]) and writes its plan ([`emit`]).
pub fn compile(files: &[(&str, &str)], root: &str, header: &Header<'_>) -> Result<Plan, Refused> {
    let program = crate::check(files, root)?;
    emit(&program, header)
}

/// [`compile`], and the name of each object of each component's scene:
/// its element's `id`, or empty text for one with none.
pub fn compile_with_names(files: &[(&str, &str)], root: &str, header: &Header<'_>) -> Result<(Plan, SceneNames), Refused> {
    let program = crate::check(files, root)?;
    emit_with_names(&program, header)
}

/// [`compile_with_names`], and the engine's records of every component
/// with a view beside the plan, with where each of the plan's scene writes
/// and engine events lands in them ([`scene`]).
pub fn compile_with_scene(files: &[(&str, &str)], root: &str, header: &Header<'_>) -> Result<(Plan, SceneNames, scene::Scene), Refused> {
    let program = crate::check(files, root)?;
    emit_with_scene(&program, header)
}

/// [`compile_with_scene`], with the folder's other files and the drawings
/// of its icons handed in beside the source files ([`crate::check_in`]).
pub fn compile_with_scene_in(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    root: &str,
    header: &Header<'_>,
) -> Result<(Plan, SceneNames, scene::Scene), Refused> {
    let program = crate::check_in(files, assets, drawings, root)?;
    emit_with_scene(&program, header)
}

/// [`compile`], and the root's tests, each step with nothing left to
/// resolve ([`test`]). A test of the root that the plan cannot run is
/// refused as any other part of the program is; `compile` writes the same
/// plan and does not write the tests.
pub fn compile_with_tests(files: &[(&str, &str)], root: &str, header: &Header<'_>) -> Result<(Plan, Vec<test::CompiledTest>), Refused> {
    let program = crate::check(files, root)?;
    emit_with_tests(&program, header)
}

/// [`compile_with_tests`], with the folder's other files and the drawings
/// of its icons handed in beside the source files ([`crate::check_in`]).
pub fn compile_with_tests_in(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    root: &str,
    header: &Header<'_>,
) -> Result<(Plan, Vec<test::CompiledTest>), Refused> {
    let program = crate::check_in(files, assets, drawings, root)?;
    emit_with_tests(&program, header)
}

/// [`compile_with_tests_in`], with external `.pr` declaration packages handed
/// in beside the source files ([`crate::check_in_with_packages`]).
pub fn compile_with_tests_in_packages(
    files: &[(&str, &str)],
    assets: &[crate::Asset<'_>],
    drawings: &[crate::Drawing<'_>],
    external: crate::ExternalPackages<'_>,
    root: &str,
    header: &Header<'_>,
) -> Result<(Plan, Vec<test::CompiledTest>), Refused> {
    let program = crate::check_in_with_packages(files, assets, drawings, &[], external, root)?;
    emit_with_tests(&program, header)
}

/// [`compile_with_tests`], checking with explicit [`crate::CheckOptions`].
pub fn compile_with_tests_options(
    files: &[(&str, &str)],
    options: crate::CheckOptions<'_>,
    root: &str,
    header: &Header<'_>,
) -> Result<(Plan, Vec<test::CompiledTest>), Refused> {
    let program = crate::check_with_options(files, options, root)?;
    emit_with_tests(&program, header)
}

/// [`compile_with_tests`], and the server program: the steps beneath every
/// `send server` line, a plan of its own, loaded as the server loads it
/// ([`steps`]), or none when no send has steps. The tests are those that
/// play a person, then each that starts with `call` ([`test::TestKind`]).
pub fn compile_with_server(files: &[(&str, &str)], root: &str, header: &Header<'_>) -> Result<(Plan, Option<Plan>, Vec<test::CompiledTest>), Refused> {
    let program = crate::check(files, root)?;
    emit_with_server(&program, header)
}

/// [`emit_with_server`] and [`emit_with_names`] in one run: the plan, the
/// server program, the root's tests and the name of each object of each
/// component's scene, each as those two give it; and beside them the
/// program's warnings ([`warnings`]), found once the plan is finished.
/// `files` are the texts the program was checked from, which an edit a
/// warning offers is judged against. A refused program has no warnings,
/// refused as its plan or its server program is written too.
pub fn emit_with_warnings(
    program: &Checked,
    files: &[(&str, &str)],
    header: &Header<'_>,
) -> (Result<(Plan, Option<Plan>, Vec<test::CompiledTest>, SceneNames), Refused>, Warnings) {
    match emit_all(program, files, header, false) {
        Ok(all) => (Ok((all.plan, all.server, all.tests, all.names)), all.warnings),
        Err(refused) => (Err(refused), Warnings::default()),
    }
}

/// Everything one run of the emitter writes of a program for a host that
/// stores or runs it ([`emit_for_host`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ForHost {
    /// The plan, as [`emit`] gives it.
    pub plan: Plan,
    /// The server program, as [`emit_with_server`] gives it.
    pub server: Option<Plan>,
    /// The root's tests, as [`emit_with_server`] gives them.
    pub tests: Vec<test::CompiledTest>,
    /// The name of each object of each component's scene, as
    /// [`emit_with_names`] gives them.
    pub names: SceneNames,
    /// The engine's records of the views, as [`emit_with_scene`] gives them.
    pub scene: scene::Scene,
    /// The program's warnings, as [`emit_with_warnings`] gives them.
    pub warnings: Warnings,
    /// The editor's map: where each element the records draw is written
    /// ([`crate::map`]). Never sent to a device.
    pub map: crate::map::Map,
    /// Publish-time media steps discovered by compiling the folder.
    pub media_steps: Vec<crate::media::MediaStep>,
    /// Uncapped unused publish-time `nuxie/media` steps (never referenced by any
    /// reachable production view, shader, canvas, or 3D scene).
    pub unused_media_resources: Vec<crate::media::UnusedMediaResource>,
    /// Uncapped unreferenced non-root components (never mounted by any reachable
    /// route, component view, `canvas` input, or `preview` block).
    pub unused_components: Vec<crate::UnusedComponent>,
    /// Live vs dead inline `svg` counts and source byte totals across Experience components.
    pub svg_metrics: crate::SvgMetrics,
    /// Summary rows for `nux check`'s media list.
    pub media_summary: Vec<crate::media::MediaSummaryRow>,
    /// Non-blocking structured advisories for independent server/operation reads (`#10`).
    pub server_read_advisories: Vec<crate::read_deps::ServerReadGroup>,
    /// Compiled recordings beside (never inside) the shipped plan.
    pub recordings: Vec<recording::CompiledRecording>,
    /// Checked build snapshot backing [`crate::lowering::Lowering`].
    pub(crate) lowering: Option<std::sync::Arc<crate::lowering::Snapshot>>,
}

/// [`emit_with_warnings`] and [`emit_with_scene`] in one run: the plan,
/// the server program, the tests, the names, the engine's records and the
/// warnings, each as those give it, all written by the same run so the
/// records are of the plan beside them. The records are written before
/// the tests' rows, as [`emit_with_scene`] writes them, and share the
/// run's one budget. A refused program has nothing else, refused as its
/// plan, its records or its server program is written.
pub fn emit_for_host(program: &Checked, files: &[(&str, &str)], header: &Header<'_>) -> Result<ForHost, Refused> {
    emit_all(program, files, header, true)
}

/// Output of [`emit_preview`]: the loaded plan, scene asset table, and editor map,
/// without server bytecode, tests, recordings, warnings, or unplayed-frame probing.
pub struct PreviewBuilt {
    pub plan: Plan,
    pub scene_assets: Vec<primer_plan::SceneAsset>,
    pub map: crate::map::Map,
}

/// Emits only what speculative preview rendering needs: `slots::lower`,
/// `Emit::program_rows`, `emit.scene()`, `emit.finish()`, `preview_values`,
/// and `map::of`.
///
/// Produces byte-for-byte identical `plan` tables and `map.components` to
/// [`emit_for_host`].
pub fn emit_preview(
    program: &Checked,
    files: &[(&str, &str)],
    header: &Header<'_>,
) -> Result<PreviewBuilt, Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    let scene = emit.scene();
    let plan = emit.finish()?;
    let previews = preview_values(program, header)?;
    let map = crate::map::of(
        lowered_program,
        program,
        plan.tables(),
        files,
        &emit.mapped,
        &previews,
        &emit.types.shapes,
    );
    Ok(PreviewBuilt {
        plan,
        scene_assets: scene.assets,
        map,
    })
}

/// Emits only the editor [`crate::map::Map`] and [`crate::lowering::Lowering`]
/// for a checked program when the caller already has authoritative `plan` and
/// `views` bytes, skipping views serialization, tests, server bytecode,
/// recordings, warnings, and unplayed-frame probing.
pub fn emit_editor_map_and_lowering(
    program: &Checked,
    files: &[(&str, &str)],
    header: &Header<'_>,
) -> Result<(crate::map::Map, crate::lowering::Lowering), Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    let plan = emit.finish()?;
    let previews = preview_values(program, header)?;
    let map = crate::map::of(lowered_program, program, plan.tables(), files, &emit.mapped, &previews, &emit.types.shapes);
    let component_map: BTreeMap<ComponentId, usize> = emit
        .components
        .iter() // unmetered: editor-only lowering snapshot
        .enumerate()
        .filter_map(|(checked_idx, plan_id)| plan_id.map(|id| (id, checked_idx)))
        .collect();
    let snapshot = std::sync::Arc::new(crate::lowering::Snapshot::new(
        lowered_program.clone(),
        files,
        header,
        component_map,
    ));
    let lowering = crate::lowering::Lowering::from_snapshot(snapshot, &plan);
    Ok((map, lowering))
}

/// Builds a [`crate::lowering::Snapshot`] matching `plan`'s component table
/// directly from a checked program, without emitting bytecode, scenes, tests,
/// server steps, previews, recordings, or editor maps.
pub(crate) fn lowering_snapshot_from_checked(
    program: &Checked,
    files: &[(&str, &str)],
    header: &Header<'_>,
    plan: &Plan,
) -> crate::lowering::Snapshot {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    let handed = |component: &ComponentDecl| lowered_program.files.get(component.file.0).map_or(usize::MAX, |file| file.handed);
    let mut routed: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    if let Some(root) = lowered_program.components.get(lowered_program.root.0)
        && let Some(router) = &root.router
    {
        for route in &router.routes { // unmetered: editor-only component id mapping
            routed.insert(route.component.0);
        }
    }
    let mut order: Vec<usize> = (0..lowered_program.components.len()) // unmetered: editor-only component id mapping
        .filter(|&index| {
            routed.contains(&index)
                || lowered_program
                    .components
                    .get(index)
                    .is_some_and(|c| !lowered_program.files.get(c.file.0).is_some_and(|f| f.external))
        })
        .collect();
    order.sort_by_key(|index| (lowered_program.components.get(*index).map_or(usize::MAX, handed), *index)); // unmetered: as above
    let (order, _) = emit.used_first(&order);
    let tables = plan.tables();
    let mut component_map = BTreeMap::new();
    let mut next_id: u32 = 0;
    for checked_idx in order {
        let Some(component) = lowered_program.components.get(checked_idx) else {
            continue;
        };
        if component.root || component.is_recording() {
            continue;
        }
        let id = ComponentId(next_id);
        next_id = next_id.saturating_add(1);
        if let Some(row) = tables.components.get(usize::try_from(id.0).unwrap_or(usize::MAX))
            && tables.string(row.name) == Some(component.name.text.as_str())
        {
            component_map.insert(id, checked_idx);
        }
    }
    crate::lowering::Snapshot::new(lowered_program.clone(), files, header, component_map)
}

/// The one run [`emit_with_warnings`] and [`emit_for_host`] share: the
/// engine's records are written when `with_scene` asks for them, and are
/// empty otherwise.
fn emit_all(program: &Checked, files: &[(&str, &str)], header: &Header<'_>, with_scene: bool) -> Result<ForHost, Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let (lowered, slot_info) = slots::lower_with_info(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.slot_lowered = slot_info;
    emit.program_rows();
    // The names as the builder holds them once the program's rows are
    // written, before the tests' rows, as [`emit_with_names`] takes them.
    let names = emit.b.scene_names();
    // The records too, as [`emit_with_scene`] writes them: of the
    // program's rows, before the tests'.
    let scene = if with_scene { emit.scene() } else { scene::Scene::default() };
    let mut tests = emit.tests();
    let plan = emit.finish()?;
    let named = std::mem::take(&mut emit.host_names);
    let server = steps::server(lowered_program, header, &meter, &mut tests, named)?;
    // Previews are evaluated in an isolated probe plan after the shipped plan
    // is finished, so they touch no byte of the plan, server program or scene.
    let previews = preview_values(program, header)?;
    unplayed_frame_values(program, header)?;
    // The editor's map, of the records: none without them.
    let map = crate::map::of(lowered_program, program, plan.tables(), files, &emit.mapped, &previews, &emit.types.shapes);
    // unmetered: editor-only lowering snapshot built after `emit.finish()`.
    let component_map: BTreeMap<ComponentId, usize> = emit
        .components
        .iter() // unmetered: editor-only lowering snapshot
        .enumerate()
        .filter_map(|(checked_idx, plan_id)| plan_id.map(|id| (id, checked_idx)))
        .collect();
    let recordings = recording::emit_recordings(program, header, &tests, &meter, with_scene)?;
    let warnings = warnings::of(program, plan.tables(), files);
    let diag_meter = Meter::new(meter::budget(program.bytes));
    let unused_media_resources = warnings::media_unused_resource::unused_media_resources(program, &diag_meter);
    let (unused_components, svg_metrics) = warnings::unused_component::analyze_components(program, files, &diag_meter);
    let lowering = with_scene.then(|| {
        std::sync::Arc::new(crate::lowering::Snapshot::new(
            lowered_program.clone(),
            files,
            header,
            component_map,
        ))
    });
    Ok(ForHost {
        plan,
        server,
        tests,
        names,
        scene,
        warnings,
        map,
        media_steps: program.media_steps.clone(),
        unused_media_resources,
        unused_components,
        svg_metrics,
        media_summary: program.media_summary.clone(),
        server_read_advisories: program.server_read_advisories.clone(),
        recordings,
        lowering,
    })
}

/// Lowers the view elements of a single `target` component from an already
/// checked and slot-lowered [`Checked`] program into resolved
/// [`crate::lowering::ElementObjectRow`]s, reusing the real emitter's view,
/// board, veil, and object-naming logic without compiling tests, server steps,
/// previews, recordings, map, warnings, or unrelated component boards.
pub(crate) fn lower_component_elements(
    program: &Checked,
    target: ComponentId,
    header: &Header<'_>,
) -> Result<Vec<Vec<crate::lowering::ElementObjectRow>>, Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let mut emit = Emit::new(program, header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    let rows = emit.lower_component_scene(target);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    Ok(rows.unwrap_or_default())
}

/// Lowers `program` through slot lowering and returns the lowered
/// [`crate::checked::ComponentDecl`] plus [`crate::lowering::ElementObjectRow`]s
/// for `(file_path, component_name)`, used when [`crate::lowering::Lowering::new_element`]
/// checks a component-scoped inserted subtree in place.
pub(crate) fn lower_checked_component_elements(
    program: &Checked,
    file_path: &str,
    component_name: &str,
    header: &Header<'_>,
) -> Result<Option<(crate::checked::ComponentDecl, Vec<Vec<crate::lowering::ElementObjectRow>>)>, Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    let Some((checked_idx, plan_id)) = lowered_program
        .components
        .iter()
        .enumerate()
        .find_map(|(idx, comp)| {
            let comp_file = lowered_program.files.get(comp.file.0).map(|f| f.path.as_str());
            (comp_file == Some(file_path) && comp.name.text == component_name)
                .then(|| emit.components.get(idx).copied().flatten().map(|id| (idx, id)))
                .flatten()
        })
    else {
        return Ok(None);
    };
    let rows = emit.lower_component_scene(plan_id);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    Ok(Some((
        lowered_program.components[checked_idx].clone(),
        rows.unwrap_or_default(),
    )))
}

/// Emitted plan and component-identity index for an in-memory spliced insert,
/// used by [`crate::lowering::Lowering::new_element_plan`] so the editor can
/// evaluate runtime bindings (`rem`, `light-dark`, props, state, `:disabled`)
/// against each live board without waiting for a room build.
pub(crate) struct EmittedInsertPlan {
    pub plan: Plan,
    pub target_component: ComponentId,
    pub target_decl: crate::checked::ComponentDecl,
    pub emitted_components: Vec<(String, String, ComponentId)>,
}

pub(crate) fn emit_checked_for_insert(
    program: &Checked,
    file_path: &str,
    component_name: &str,
    header: &Header<'_>,
) -> Result<Option<EmittedInsertPlan>, Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    let _scene = emit.scene();
    let plan = emit.finish()?;
    let mut emitted_components = Vec::new();
    let mut target: Option<(usize, ComponentId)> = None;
    for (idx, comp) in lowered_program.components.iter().enumerate() {
        let Some(plan_id) = emit.components.get(idx).copied().flatten() else {
            continue;
        };
        let Some(comp_file) = lowered_program.files.get(comp.file.0).map(|f| f.path.as_str()) else {
            continue;
        };
        if comp_file == file_path && comp.name.text == component_name {
            target = Some((idx, plan_id));
        }
        emitted_components.push((comp_file.to_owned(), comp.name.text.clone(), plan_id));
    }
    let Some((target_checked_idx, target_component)) = target else {
        return Ok(None);
    };
    Ok(Some(EmittedInsertPlan {
        plan,
        target_component,
        target_decl: lowered_program.components[target_checked_idx].clone(),
        emitted_components,
    }))
}

/// [`emit_with_tests`], and the server program, as [`compile_with_server`].
pub fn emit_with_server(program: &Checked, header: &Header<'_>) -> Result<(Plan, Option<Plan>, Vec<test::CompiledTest>), Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let (lowered, slot_info) = slots::lower_with_info(program, &meter);
    let lowered_program = lowered.as_ref();
    let mut emit = Emit::new(lowered_program, header, &meter);
    emit.unlowered = program;
    emit.slot_lowered = slot_info;
    emit.program_rows();
    let mut tests = emit.tests();
    let plan = emit.finish()?;
    // The server program answers the sends the Experience plan names by
    // the same names, so it starts from the declarations they are.
    let named = std::mem::take(&mut emit.host_names);
    let server = steps::server(lowered_program, header, &meter, &mut tests, named)?;
    let _ = preview_values(program, header)?;
    unplayed_frame_values(program, header)?;
    Ok((plan, server, tests))
}

/// [`emit`], and the root's tests, as [`compile_with_tests`].
pub fn emit_with_tests(program: &Checked, header: &Header<'_>) -> Result<(Plan, Vec<test::CompiledTest>), Refused> {
    emit_tests_with_work(program, header).0
}

/// [`emit_with_tests`], and the work it spent against its budget.
pub fn emit_tests_with_work(program: &Checked, header: &Header<'_>) -> (Result<(Plan, Vec<test::CompiledTest>), Refused>, Work) {
    let meter = Meter::new(meter::budget(program.bytes));
    let (lowered, slot_info) = slots::lower_with_info(program, &meter);
    let mut emit = Emit::new(lowered.as_ref(), header, &meter);
    emit.unlowered = program;
    emit.slot_lowered = slot_info;
    emit.program_rows();
    let tests = emit.tests();
    let result = emit.finish().and_then(|plan| {
        let _ = preview_values(program, header)?;
        unplayed_frame_values(program, header)?;
        Ok((plan, tests))
    });
    (result, meter.work())
}

/// The plan of a checked program, loaded.
///
/// It never panics, and its work is bounded as the module says.
pub fn emit(program: &Checked, header: &Header<'_>) -> Result<Plan, Refused> {
    emit_with_work(program, header).0
}

/// [`emit`], and the name of each object of each component's scene, as
/// [`compile_with_names`].
pub fn emit_with_names(program: &Checked, header: &Header<'_>) -> Result<(Plan, SceneNames), Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let mut emit = Emit::new(lowered.as_ref(), header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    // Each name copied once more, as long as it was charged when made.
    let names = emit.b.scene_names();
    let plan = emit.finish()?;
    let _ = preview_values(program, header)?;
    unplayed_frame_values(program, header)?;
    Ok((plan, names))
}

/// [`emit_with_names`], and the engine's records, as [`compile_with_scene`].
pub fn emit_with_scene(program: &Checked, header: &Header<'_>) -> Result<(Plan, SceneNames, scene::Scene), Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let mut emit = Emit::new(lowered.as_ref(), header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    let names = emit.b.scene_names();
    let scene = emit.scene();
    let plan = emit.finish()?;
    let _ = preview_values(program, header)?;
    unplayed_frame_values(program, header)?;
    Ok((plan, names, scene))
}

/// [`emit`], and the work it spent against its budget, so a test can
/// require that no program takes more.
pub fn emit_with_work(program: &Checked, header: &Header<'_>) -> (Result<Plan, Refused>, Work) {
    let meter = Meter::new(meter::budget(program.bytes));
    let lowered = slots::lower(program, &meter);
    let mut emit = Emit::new(lowered.as_ref(), header, &meter);
    emit.unlowered = program;
    emit.program_rows();
    let result = emit.finish().and_then(|plan| {
        let _ = preview_values(program, header)?;
        unplayed_frame_values(program, header)?;
        Ok(plan)
    });
    (result, meter.work())
}

/// Why code stopped being written: a refusal was given, or the budget ran
/// out.
#[derive(Debug, Clone, Copy)]
pub(super) struct Stop;

/// Writing some code, which may stop.
pub(super) type Gen = Result<(), Stop>;

/// Where code runs, which decides what it may read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum At {
    /// The root's own code: an action, a derive, what a route gives, a
    /// task.
    Root,
    /// A root slot's starting value, worked out when a record is made.
    Start,
    /// The own code of a component other than the root, by its position.
    Component(usize),
}

/// The place code is written for.
#[derive(Debug, Clone)]
pub(super) struct Cx<'p> {
    pub(super) at: At,
    /// The component whose members the code reads, by position.
    pub(super) component: Option<usize>,
    /// For code worked out in place, the local holding each value it
    /// receives; otherwise its values are the row's parameters.
    pub(super) frame: Option<Vec<u16>>,
    /// With no frame, the type of each value the row receives.
    pub(super) params: Vec<&'p Ty>,
    /// For code worked out in place, each value it receives that is a
    /// location, by position. A location is never kept in a local (the
    /// plan refuses one there), so each read works it out again; what it
    /// reads holds its starting value through the whole action.
    pub(super) held: Vec<Option<Deferred<'p>>>,
    /// The file the code is written in.
    pub(super) file: FileId,
}

/// A location an action run in place receives: the value as written
/// where the action is run, the place it is written in and the `let`s
/// set there. Both are shared, so an action that hands its locations on
/// copies neither.
#[derive(Debug, Clone)]
pub(super) struct Deferred<'p> {
    pub(super) value: &'p Expr,
    pub(super) cx: Rc<Cx<'p>>,
    pub(super) lets: Rc<Vec<u16>>,
}

/// What the host knows by its name alone, apart from what it answers: a
/// send with an answer type, or a told one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Named {
    Extern,
    Send,
}

/// What one call of a declaration hands, made by [`Emit::stated`]: each
/// value in the order of the row the call is made through, or none where
/// an optional one is left out, its type there, and the shape it states
/// for each parameter with no type, or none where it leaves one out (the
/// key of [`Emit::extern_for`]).
pub(super) struct Stated<'p> {
    pub values: Vec<Option<&'p Expr>>,
    pub types: Vec<&'p Ty>,
    pub shapes: Vec<Option<ShapeId>>,
}

/// Uniqueness key for a send or source declaration in the host's namespace:
/// client declarations are qualified by `(library, name)` where `library` is
/// `Some("<pkg>/<module>")` for shipped/external libraries and `None` for
/// local Experience files; server declarations remain unique by name alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum HostNameKey<'p> {
    Client { library: Option<&'p str>, name: &'p str },
    Server(&'p str),
}

impl HostNameKey<'_> {
    fn len(self) -> usize {
        match self {
            HostNameKey::Client { library, name } => library.map_or(0, str::len).saturating_add(name.len()),
            HostNameKey::Server(name) => name.len(),
        }
    }
}

fn host_name_key<'p>(program: &'p Checked, file: FileId, place: Side, name: &'p str) -> HostNameKey<'p> {
    match place {
        Side::Client | Side::Web => {
            let library = program.files.get(file.0).filter(|f| f.is_library()).map(|f| f.path.as_str());
            HostNameKey::Client { library, name }
        }
        Side::Server => HostNameKey::Server(name),
    }
}

/// The first two declarations under each host namespace key, in path order:
/// each its position among the externs then the sends, and its file.
type Holders<'p> = BTreeMap<HostNameKey<'p>, [Option<(usize, FileId)>; 2]>;

/// The first two declarations of each key of `declared`, in the order of
/// their files' paths, then of their positions: one pass, each charged
/// its lookup and the paths it compares, at most two.
fn first_two<'p>(meter: &Meter, declared: impl Iterator<Item = (HostNameKey<'p>, FileId)>, path_of: impl Fn(FileId) -> &'p str) -> Holders<'p> {
    let mut holders: Holders<'p> = BTreeMap::new();
    for (at, (key, file)) in meter.each(declared.enumerate()) {
        meter.charge(code::find(holders.len(), key.len()));
        let before = |one: (usize, FileId), other: (usize, FileId)| {
            let (one_path, other_path) = (path_of(one.1), path_of(other.1));
            meter.charge(code::scan(1, one_path.len().min(other_path.len())));
            (one_path, one.0) < (other_path, other.0)
        };
        let new = (at, file);
        let [first, second] = holders.entry(key).or_insert([None, None]);
        let (held_first, held_second) = (*first, *second);
        match held_first {
            None => *first = Some(new),
            Some(held) if before(new, held) => (*first, *second) = (Some(new), Some(held)),
            Some(_) if held_second.is_none_or(|held| before(new, held)) => *second = Some(new),
            Some(_) => {}
        }
    }
    holders
}

/// An action made for a request that runs later.
struct Later<'p> {
    /// Its label: the request as written, made distinct from every other
    /// such action's ([`Emit::gather`]).
    name: String,
    takes: Vec<&'p Ty>,
    request: &'p Request,
}

/// What a row's body leaves on the stack.
#[derive(Debug, Clone, Copy)]
enum Leaves<'t> {
    /// One value of this type: a starting value, a derive, a condition.
    Value(&'t Ty),
    /// Nothing: an action's lines.
    Nothing,
}

/// A derive row made for a `derive` outside any component.
#[derive(Debug, Clone, Copy)]
enum FactRow {
    NotMade,
    /// Being written: a read of it now is a loop the checker refuses.
    Making,
    Made(DeriveId),
    /// Writing it was refused once; reading it again refuses nothing more.
    Refused,
}

pub(super) struct Emit<'p> {
    program: &'p Checked,
    /// Unlowered program (before [`slots::lower`] moves `UseDecl::children` into
    /// synthetic components), used to recover sheet `swipe=` controls written
    /// inside passed slot content.
    unlowered: &'p Checked,
    b: Builder,
    /// Held by reference, so a loop through it does not hold the emitter.
    meter: &'p Meter,
    strings: RefCell<Strings>,
    types: types::Types,
    hosts: known::Hosts,
    refusals: Vec<Raised>,
    /// The faults of the compiler's own met: each stops what it was
    /// writing, as a refusal does, and the plan is not loaded.
    faults: Vec<Faulted>,
    /// Where the code being written was written, for a refusal.
    at: (FileId, Span),
    depth: usize,
    /// The levels past [`crate::limits::MAX_EMIT_DEPTH`] what is being
    /// written may go: [`crate::limits::WAITING_LEVEL`] for a task's waiting
    /// condition, else none.
    waiting_level: usize,
    /// The line of the action being written that is being written, to
    /// blame for what one run of it makes; and how deeply the lines being
    /// written are those of actions run in place on it.
    line: Option<(FileId, Span)>,
    inlined: u32,
    /// The root's slots, by its states' positions.
    slots: Vec<SlotId>,
    /// The root's mutation rows, by its mutations' positions.
    mutations: Vec<primer_plan::MutationId>,
    /// What each of the root's mutations does with a second send, by its
    /// mutations' positions.
    modes: Vec<primer_plan::Mode>,
    /// The root's read rows, by the positions of its resources that ask a
    /// source: each made where it is worked out among the derives.
    reads: Vec<Option<primer_plan::ReadId>>,
    /// The root's derive rows for Level-2 publish-time media resources (those
    /// expanding over finite-domain selectors), indexed by read position.
    media_derives: Vec<Option<DeriveId>>,
    /// The slot of each `let` of the action being written, by the
    /// action's numbering, and below it those of each action that runs
    /// it in place.
    lets: Vec<Rc<Vec<u16>>>,
    /// Whether a view `match` gives a case name, so an expression may read
    /// one whose `match` it does not hold ([`Checked::matched`]).
    views_name: bool,
    /// Each case name in reach of the code being written, innermost last:
    /// the id it is read by ([`crate::checked::Read::Matched`]), the local
    /// that holds what its `match` matched, and whether that is an option,
    /// taken apart where the name is read. A value `match` puts its own in
    /// reach while its case is written ([`Self::dispatch`]); a view's are
    /// worked out at the start of the expression that reads them
    /// ([`Self::hoisted`]).
    in_reach: Vec<(usize, u16, bool)>,
    /// How many of the expressions being written are inside one whose
    /// reads of a view's case names were found and worked out
    /// ([`Self::hoisted`]): inside one, none is looked for again.
    hoisting: u32,
    /// The ids of the case names in reach of the key being written,
    /// innermost last ([`identity`]).
    case_names: RefCell<Vec<usize>>,
    /// The root's derive rows, by its derives' positions, once made.
    derives: Vec<Option<DeriveId>>,
    /// The derive rows for `derive`s outside any component, by position.
    facts: Vec<FactRow>,
    /// Whether each derive row, by its number, gives a length of time from
    /// `since`, which changes with time ([`code::Code::time`]).
    timed: Vec<bool>,
    /// The first declaration row made of each send with an answer type,
    /// by the program's externs; the host performs each where it runs. A
    /// test names the declaration by it, and its runner finds the
    /// declaration's other rows by its name ([`Emit::extern_for`]).
    externs: Vec<Option<ExternId>>,
    /// Every declaration row made, by the declaration and the shapes its
    /// calls state ([`Emit::extern_for`]).
    rows: BTreeMap<(Named, usize, Vec<Option<ShapeId>>), ExternId>,
    performed: Vec<(String, Place)>,
    /// Where each declaration row runs, by its number: told ones too.
    places: Vec<Place>,
    /// The declaration the plans name by each host namespace key, a send with
    /// an answer type by its position among the externs and a told send by the
    /// externs' count and its position among the sends ([`Self::one_name`]):
    /// client declarations are qualified by `(library, name)` while server
    /// declarations remain unique by `name`.
    host_names: BTreeMap<HostNameKey<'p>, usize>,
    /// The first declaration row made of each told send, by the program's
    /// sends, as [`Emit::externs`] for a send with an answer type.
    sends: Vec<Option<ExternId>>,
    /// The first two externs and sends declared under each name, in path
    /// order, the sends after the externs: made the first time a second
    /// declaration of a name is refused ([`Self::one_name`]) and read by
    /// each refusal after it. None is made for a program that declares no
    /// name twice.
    holders: Option<Holders<'p>>,
    /// The component rows, by the program's components; none for the root.
    components: Vec<Option<ComponentId>>,
    /// The router's slot, in a program with a `routes` table.
    router_slot: Option<SlotId>,
    /// Each `expect saved` of the tests: its slot, and its state's name as
    /// written and where. Each is held to a saved slot once the plan is
    /// finished ([`Emit::refuse_unsaved_expected`]).
    expected_saved: Vec<(SlotId, &'p str, (FileId, Span))>,
    /// The router's route rows, by the table's routes.
    stack_routes: Vec<primer_plan::StackRouteId>,
    later: Vec<Later<'p>>,
    /// Each request's actions, by the request's structure; one for each
    /// list of types it takes.
    later_by_key: BTreeMap<identity::Structure, Vec<usize>>,
    /// How many actions each label was given to, so each is given once.
    later_labels: BTreeMap<String, usize>,
    /// How many actions had their home set, and how many ops all bodies
    /// hold: what the builder's last pass reads.
    homed: usize,
    ops: usize,
    /// The object of each element of a view that is one, and the region
    /// of each view `if`, by the component's row and where the element or
    /// the `if` is written: what a test step names an element by
    /// ([`test`]).
    view_objects: HashMap<(ComponentId, Span), primer_plan::ObjectId>,
    /// The top of each part of a view made by command, either with its
    /// component's instance or as the root of a created arm
    /// ([`Emit::arm_can_create`]), by the component's row and where the
    /// element is written.
    view_made: HashMap<(ComponentId, Span), scene::ViewMade>,
    /// True while emitting a standalone recording component's command-view plan
    /// (`emit_recording_artboard`): allows the recording component itself to be
    /// command-made and interleaves its `nux/recording` host tags into its view.
    for_recording: bool,
    /// Whether each checked component is wholly made by command
    /// ([`Self::decide_made_and_placed`]).
    components_made_flags: Vec<bool>,
    /// Every `UseDecl` placed in its parent (`Arm::Placed`, no host), keyed by
    /// its enclosing component and span so identical spans in different files
    /// never collide; computed once by [`Self::decide_made_and_placed`].
    placed_uses: std::collections::HashSet<(crate::checked::ComponentId, Span)>,
    /// Whether each checked component is used at any placed site whose
    /// screen-reader hiding may hide it (`hiding_of != Some(false)`), so its
    /// roots carry a `SemanticDataBase` child under their box.
    placed_site_hidden: Vec<bool>,
    /// Per-component screen-level `move` flight keys (`id -> 1-based key`),
    /// populated once in [`Self::decide_made_and_placed`] when the program has
    /// a `move` route.
    flight_keys: Vec<HashMap<&'p str, u32>>,
    /// Synthetic inherited `color` and `color-scheme` prop positions per
    /// checked component, populated in [`Self::emit_component`] only for
    /// components reached under an ancestor `color=` or `color-scheme=`.
    inherited_props: Vec<InheritedProps>,
    view_regions: HashMap<(ComponentId, Span), primer_plan::RegionId>,
    /// Each `for` loop lowered on a component: `(enclosing_comp, for_span)` ->
    /// `(for_region, row_component)` (authored or synthesized by `lower_for`).
    view_fors: HashMap<(ComponentId, Span), (primer_plan::RegionId, ComponentId)>,
    /// Each use, by its component's row and where it is written: the
    /// region that shows it, the arm, and the component it shows.
    view_uses: HashMap<(ComponentId, Span), (primer_plan::RegionId, u32, ComponentId)>,
    /// Synthetic slot-fill components attached to a use, by its caller's row,
    /// the use's span, and the slot name (`None` for default `slot`, `Some(name)`
    /// for named `slot <name>`) — for test path resolution in [`test`].
    view_slot_fills: HashMap<(ComponentId, Span, Option<String>), ComponentId>,
    /// Secondary index of all synthetic slot-fill components attached to a use
    /// regardless of slot name (`(caller_comp, use_span) -> Vec<slot_comp>`),
    /// for $O(1)$ multi-level slot forwarding traversal in [`test`].
    view_slot_fills_by_span: HashMap<(ComponentId, Span), Vec<ComponentId>>,
    /// Reverse map from emitted `primer_plan::ComponentId` to its lowered
    /// `checked::ComponentId` index, used by [`test`] to consult `slot_lowered`.
    emitted_to_checked: HashMap<ComponentId, crate::checked::ComponentId>,
    /// Slot-specialization metadata (pruned `if`s, specialized components) from
    /// [`slots::lower_with_info`].
    slot_lowered: slots::LoweredInfo,
    /// Each `RegionKind::Children` emitted by a slotted component: its region
    /// id, whether it is conditionally guarded, and its span.
    view_children: HashMap<ComponentId, Vec<(primer_plan::RegionId, bool, Span)>>,
    /// The handler of each press, by its component's row and its object:
    /// what a swipe's control runs ([`Emit::swipe_rows`]).
    view_taps: HashMap<(ComponentId, primer_plan::ObjectId), primer_plan::HandlerId>,
    /// Each component's view as its rows were written, for the engine's
    /// records ([`scene`]).
    viewed: Vec<scene::Viewed<'p>>,
    /// Each artboard written, with where each element of its view sits
    /// and is drawn: what the editor's map is made from ([`crate::map`]).
    mapped: Vec<crate::map::Mapped<'p>>,
    /// Each task row that can start an Experience, in the order written:
    /// the side that judges it with no Experience open, and whether it
    /// starts once ever ([`Emit::rest_rows`]).
    starting: Vec<(TaskId, Side, bool)>,
    /// Each task row's waiting condition and the condition it is judged
    /// standing by (`TaskDecl::open`), in the order written, written once
    /// the machine has said which tasks are standing ([`Emit::standing`]).
    waiting: Vec<(TaskId, Done<'p>, Done<'p>)>,
    /// What the machine works each frame value out as that is not written
    /// out, by its block and where its value is written
    /// ([`Emit::frame_values`]).
    pub(super) frame_values: HashMap<(usize, Span), primer_plan::Value>,
    /// Whether [`Emit::frame_values`] works out the blocks nothing plays
    /// ([`unplayed_frame_values`]) rather than the blocks a shipped
    /// component plays.
    unplayed_frames: bool,
    /// ShapeId of `nux/app`'s `Device` shape when imported.
    pub(super) device_shape: Option<ShapeId>,
    /// Whether this program reads `device.supportsHaptics` (or constructs/exposes
    /// `Device` outside `nux/app::device`), requiring the 4-field `Device` shape.
    pub(super) uses_device_supports_haptics: bool,
    /// Per-component transitive flag: whether each action executes `Step::Haptic`.
    haptic_actions: Vec<Vec<bool>>,
    /// Per-component transitive flag: whether each action prop can reach `Step::Haptic`.
    haptic_props: Vec<Vec<bool>>,
}

/// Synthetic prop positions added at the end of a component's plan props when
/// any use site passes an inherited `color`, `color-scheme`, screen-reader
/// hiding, or stack placement mode into it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct InheritedProps {
    /// Plan prop position for `Option<Text>` inherited `color` (light-env value).
    pub(super) color: Option<u16>,
    /// Plan prop position for `Option<Text>` inherited `color` when device
    /// environment is dark (synthesized only when an ancestor `color=` can
    /// vary with `EnvField::Dark`, keeping `ArmProp` bodies free of `Env` reads).
    pub(super) color_dark: Option<u16>,
    /// Plan prop position for `Option<Bool>` inherited `color-scheme` (`dark`).
    pub(super) dark: Option<u16>,
    /// Plan prop position for `Bool` inherited screen-reader hiding, used when
    /// a placed use site hides a component whose own root also has hiding or
    /// that forwards through a top-level `use`.
    pub(super) hidden: Option<u16>,
    /// Plan prop position for `Number` inherited stack mode (`0` normal,
    /// `1` stack flow child, `2` stack floating child), used when a component
    /// with a top-level `use` is placed inside a `stack`.
    pub(super) stack: Option<u16>,
    /// Plan prop position for `Bool` inherited flight-key suppression (`false`
    /// when presented as a route root, `true` when placed inside another
    /// component), used when a `move`-keyed screen component is also placed via
    /// `use` / `for` so its screen-level flight keys never collide with the
    /// caller's artboard.
    pub(super) suppress_flight: Option<u16>,
}

/// Per-component synthetic-prop flags computed by [`Emit::decide_inherited`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct InheritedNeeds {
    color: bool,
    color_dark: bool,
    scheme: bool,
    hidden: bool,
    stack: bool,
    suppress_flight: bool,
}

/// Synthetic prop names: spaces ensure they never collide with authored props.
const INHERITED_COLOR_PROP: &str = "inherited color";
const INHERITED_COLOR_DARK_PROP: &str = "inherited color dark";
const INHERITED_DARK_PROP: &str = "inherited dark";
const INHERITED_HIDDEN_PROP: &str = "inherited hidden";
const INHERITED_STACK_PROP: &str = "inherited stack";
const INHERITED_SUPPRESS_FLIGHT_PROP: &str = "inherited suppress flight";
/// Synthetic binding key on a root element whose `position` follows `inherited.stack`.
pub(super) const INHERITED_STACK_KEY: &str = "inherited stack";
/// Synthetic binding key on an element or placed use whose `flightKey` is
/// cleared when `inherited.suppress_flight` is true.
pub(super) const INHERITED_FLIGHT_KEY: &str = "inherited flight key";

/// Whether `shown` (a `color=` attribute's value) can vary with
/// `EnvField::Dark` (a `light-dark(...)` color or dark-varying token when no
/// local `color-scheme` fixes it, or a `Shown::Unset` branch inheriting an
/// ancestor's dark-dependent color).
/// Layout and color/scheme context inherited from a receiver component's
/// `children` placement (following transitive slot forwarding when the receiver
/// passes `children` into another slotted component).
#[derive(Clone, Copy, Default)]
pub(super) struct SlotReceiverContext<'p> {
    pub(super) color: Option<&'p crate::checked::AttributeDecl>,
    pub(super) color_owner: Option<usize>,
    pub(super) scheme: Option<crate::checked::Scheme>,
    pub(super) parent: Option<&'p ElementDecl>,
    pub(super) floats_first: bool,
}

pub(super) fn receiver_slot_context<'p>(program: &'p Checked, meter: &Meter, receiver: usize) -> SlotReceiverContext<'p> {
    let mut visited: Vec<usize> = Vec::new();
    receiver_slot_context_in(program, meter, receiver, &mut visited).unwrap_or_default()
}

/// Union of `(has_color, has_color_dark, has_scheme)` across ALL `children`
/// placements (and transferable `slot_uses` carriers) of `receiver`, so a
/// caller's slot-fill component declares all inherited props any placement may
/// supply at run time.
fn receiver_slot_inherited(
    program: &Checked,
    meter: &Meter,
    tokens: &[crate::checked::TokenDecl],
    receiver: usize,
    caller_local_scheme: bool,
) -> (bool, bool, bool) {
    let mut visited: Vec<usize> = Vec::new();
    let mut out = (false, false, false);
    collect_receiver_slot_inherited(program, meter, tokens, receiver, false, false, caller_local_scheme, &mut visited, &mut out);
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_receiver_slot_inherited(
    program: &Checked,
    meter: &Meter,
    tokens: &[crate::checked::TokenDecl],
    comp_idx: usize,
    cur_color: bool,
    cur_color_dark: bool,
    cur_scheme: bool,
    visited: &mut Vec<usize>,
    out: &mut (bool, bool, bool),
) {
    meter.charge(visited.len().saturating_add(1));
    if visited.contains(&comp_idx) || visited.len() > program.max_view_depth() as usize {
        return;
    }
    let Some(comp) = program.components.get(comp_idx) else { return };
    visited.push(comp_idx);
    let mut stack: Vec<(&ViewNode, bool, bool, bool, bool)> = meter
        .each(&comp.view)
        .map(|node| (node, cur_color, cur_color_dark, cur_scheme, false))
        .collect();
    // unmetered: each node pushed once after being metered
    while let Some((node, has_color, has_color_dark, local_scheme, has_scheme)) = stack.pop() {
        match node {
            ViewNode::Element(el) => {
                let next_has_scheme = has_scheme || el.scheme.is_some();
                let next_local_scheme = local_scheme || el.scheme.is_some();
                let mut next_color = has_color;
                let mut next_color_dark = has_color_dark;
                if let Some(attr) = meter.each(&el.attributes).find(|a| a.name.text == "color") {
                    next_color = true;
                    let uses_dark = color_uses_dark(meter, tokens, &attr.value, false, next_local_scheme)
                        || attr.disabled.as_ref().is_some_and(|part| color_uses_dark(meter, tokens, part, false, next_local_scheme));
                    next_color_dark = uses_dark;
                }
                for child in meter.each(&el.children) {
                    stack.push((child, next_color, next_color_dark, next_local_scheme, next_has_scheme));
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                stack.push((then.as_ref(), has_color, has_color_dark, local_scheme, has_scheme));
                if let Some(otherwise) = otherwise {
                    stack.push((otherwise.as_ref(), has_color, has_color_dark, local_scheme, has_scheme));
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    stack.push((&case.shows, has_color, has_color_dark, local_scheme, has_scheme));
                }
            }
            ViewNode::Use(used) => {
                let next_has_scheme = has_scheme || used.scheme.is_some();
                let next_local_scheme = local_scheme || used.scheme.is_some();
                if let Some((fill_comp, _)) = &used.slot_fill
                    && program.components.get(fill_comp.0).is_some_and(|c| c.slot.is_some())
                {
                    collect_receiver_slot_inherited(
                        program,
                        meter,
                        tokens,
                        fill_comp.0,
                        has_color,
                        has_color_dark,
                        next_local_scheme,
                        visited,
                        out,
                    );
                    if next_has_scheme {
                        out.2 = true;
                    }
                    collect_receiver_slot_inherited(
                        program,
                        meter,
                        tokens,
                        used.component.0,
                        has_color,
                        has_color_dark,
                        next_local_scheme,
                        visited,
                        out,
                    );
                }
            }
            ViewNode::For(_) => {}
            ViewNode::Children { .. } => {
                out.0 |= has_color;
                out.1 |= has_color_dark;
                out.2 |= has_scheme;
            }
        }
    }
    visited.pop();
}

fn receiver_slot_context_in<'p>(
    program: &'p Checked,
    meter: &Meter,
    comp_idx: usize,
    visited: &mut Vec<usize>,
) -> Option<SlotReceiverContext<'p>> {
    meter.charge(visited.len().saturating_add(1));
    if visited.contains(&comp_idx) || visited.len() > program.max_view_depth() as usize {
        return None;
    }
    let comp = program.components.get(comp_idx)?;
    visited.push(comp_idx);
    let found = find_children_ctx(program, meter, comp_idx, &comp.view, None, false, None, None, None, visited);
    visited.pop();
    found
}

#[allow(clippy::too_many_arguments)]
fn find_children_ctx<'p>(
    program: &'p Checked,
    meter: &Meter,
    owner_comp: usize,
    nodes: &'p [ViewNode],
    cur_parent: Option<&'p ElementDecl>,
    cur_floats: bool,
    cur_color: Option<&'p crate::checked::AttributeDecl>,
    cur_color_owner: Option<usize>,
    cur_scheme: Option<crate::checked::Scheme>,
    visited: &mut Vec<usize>,
) -> Option<SlotReceiverContext<'p>> {
    let stack = cur_parent.is_some_and(|el| el.tag.text == "stack");
    let pinned = |attributes: &[crate::checked::AttributeDecl]| {
        meter.each(attributes).any(|attribute| words::PINS.contains(&attribute.name.text.as_str())) // unmetered: four words
    };
    let flow = if stack {
        meter.each(nodes).position(|node| match node {
            ViewNode::Element(element) => !pinned(&element.attributes),
            ViewNode::Use(used) => !used.placement_carrier && !pinned(&used.attributes),
            ViewNode::If { .. } | ViewNode::Match { .. } | ViewNode::For(_) | ViewNode::Children { .. } => false,
        })
    } else {
        None
    };
    let node_floats = if stack { flow.is_some() } else { cur_floats };
    for node in meter.each(nodes) {
        match node {
            ViewNode::Children { .. } => {
                return Some(SlotReceiverContext {
                    color: cur_color,
                    color_owner: cur_color_owner,
                    scheme: cur_scheme,
                    parent: cur_parent,
                    floats_first: node_floats,
                });
            }
            ViewNode::Element(el) => {
                let own_color = meter.each(&el.attributes).find(|a| a.name.text == "color");
                let (next_color, next_color_owner) = match own_color {
                    Some(attr) => (Some(attr), Some(owner_comp)),
                    None => (cur_color, cur_color_owner),
                };
                let next_scheme = el.scheme.or(cur_scheme);
                if let Some(found) = find_children_ctx(program, meter, owner_comp, &el.children, Some(el), false, next_color, next_color_owner, next_scheme, visited) {
                    return Some(found);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                let side_floats = stack || cur_floats;
                if let Some(found) = find_children_ctx(program, meter, owner_comp, core::slice::from_ref(then.as_ref()), cur_parent, side_floats, cur_color, cur_color_owner, cur_scheme, visited) {
                    return Some(found);
                }
                if let Some(otherwise) = otherwise
                    && let Some(found) = find_children_ctx(program, meter, owner_comp, core::slice::from_ref(otherwise.as_ref()), cur_parent, side_floats, cur_color, cur_color_owner, cur_scheme, visited)
                {
                    return Some(found);
                }
            }
            ViewNode::Match { cases, .. } => {
                let side_floats = stack || cur_floats;
                for case in meter.each(cases) {
                    if let Some(found) = find_children_ctx(program, meter, owner_comp, core::slice::from_ref(&case.shows), cur_parent, side_floats, cur_color, cur_color_owner, cur_scheme, visited) {
                        return Some(found);
                    }
                }
            }
            ViewNode::Use(used) => {
                if let Some((fill_comp, _)) = &used.slot_fill
                    && program.components.get(fill_comp.0).is_some_and(|c| c.slot.is_some())
                    && let Some(inner) = receiver_slot_context_in(program, meter, fill_comp.0, visited)
                {
                    let outer = receiver_slot_context_in(program, meter, used.component.0, visited).unwrap_or_default();
                    let parent = inner.parent.or(outer.parent).or(cur_parent);
                    let floats_first = if inner.parent.is_some() {
                        inner.floats_first
                    } else if let Some(outer_parent) = outer.parent {
                        let inner_has_flow = outer_parent.tag.text == "stack"
                            && program.components.get(fill_comp.0).is_some_and(|c| {
                                meter.each(&c.view).any(|n| match n {
                                    ViewNode::Element(e) => !pinned(&e.attributes),
                                    ViewNode::Use(u) => !u.placement_carrier && !pinned(&u.attributes),
                                    _ => false,
                                })
                            });
                        outer.floats_first || inner.floats_first || inner_has_flow
                    } else {
                        node_floats
                    };
                    let (color, color_owner) = if inner.color.is_some() {
                        (inner.color, inner.color_owner)
                    } else if outer.color.is_some() {
                        (outer.color, outer.color_owner)
                    } else {
                        (cur_color, cur_color_owner)
                    };
                    let scheme = inner.scheme.or(outer.scheme).or(used.scheme).or(cur_scheme);
                    return Some(SlotReceiverContext { color, color_owner, scheme, parent, floats_first });
                }
            }
            ViewNode::For(_) => {}
        }
    }
    None
}

fn color_uses_dark(meter: &Meter, tokens: &[crate::checked::TokenDecl], shown: &Shown, above_dark: bool, local_scheme: bool) -> bool {
    let mut stack = vec![shown];
    while let Some(node) = stack.pop() {
        meter.charge(1);
        match node {
            Shown::Chosen { then, otherwise, .. } => {
                stack.push(then.as_ref());
                stack.push(otherwise.as_ref());
            }
            Shown::Unset => {
                if above_dark {
                    return true;
                }
            }
            Shown::Color(_) | Shown::Token(_) => {
                if !local_scheme && node.environed(tokens).is_some_and(|e| e.fixed(None).is_none()) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// The name of the action an `on rest` row runs, which has nothing in it:
/// no name an author writes holds a space.
const REST_ACTION: &str = "at rest";

/// The name of each derive row a frame value is worked out from, in the
/// copy of the plan that works it out and is let go ([`Emit::frame_values`]):
/// no name an author writes holds a space.
const FRAME_VALUE: &str = "frame value";

/// The name of a derive row written for a `preview` prop value in the
/// isolated probe plan that works it out ([`preview_values`]).
const PREVIEW_VALUE: &str = "preview value";

/// Works out the frame values of every `keyframes` block nothing plays, in
/// an emit of its own whose plan is let go: such a block is checked as any
/// other (`keyframes.value`), and writes no row into the plan that ships
/// (UNIV-8213 round 4).
fn unplayed_frame_values(program: &Checked, header: &Header<'_>) -> Result<(), Refused> {
    let meter = Meter::new(meter::budget(program.bytes));
    let mut emit = Emit::new(program, header, &meter);
    emit.unplayed_frames = true;
    let Some(root) = emit.root() else { return Ok(()) };
    emit.frame_values(root);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    Ok(())
}

/// Works out each prop value of every `preview` block through the emitter and
/// [`nux_machine::value_at_start`] in an isolated probe plan, returning one
/// list of `(prop_index, Value)` per preview in [`Checked::previews`] order.
///
/// Running in a separate [`Emit`] and [`Builder`] guarantees that no byte of
/// the shipped plan, its string pool, its type table or its device budget is
/// affected by any preview block.
fn preview_values(program: &Checked, header: &Header<'_>) -> Result<Vec<Vec<(usize, primer_plan::Value)>>, Refused> {
    if program.previews.is_empty() {
        return Ok(Vec::new());
    }
    let meter = Meter::new(meter::budget(program.bytes));
    let mut emit = Emit::new(program, header, &meter);
    let mut results: Vec<Vec<(usize, primer_plan::Value)>> = vec![Vec::new(); program.previews.len()]; // unmetered: one slot per preview
    let mut worked: Vec<(usize, usize, FileId, Span, Done<'_>, primer_plan::TypeId)> = Vec::new();
    for (preview_index, preview) in meter.each(program.previews.iter().enumerate()) {
        let Some(component) = program.components.get(preview.component.0) else { continue };
        for prop in meter.each(&preview.props) {
            let Some(field) = component.props.get(prop.prop) else { continue };
            if matches!(field.ty, Ty::Action(_)) {
                continue;
            }
            emit.at = (preview.file, prop.value.span);
            let cx = Cx {
                at: At::Start,
                component: emit.root_index(),
                frame: None,
                params: Vec::new(),
                held: Vec::new(),
                file: preview.file,
            };
            let mut code = Code::new(program, emit.meter);
            let written = emit.expr_as(&mut code, &cx, &prop.value, &field.ty);
            let refused = written.is_err();
            let done = emit.finished(code, written, Leaves::Value(&field.ty));
            if let (Ok(ty), false) = (emit.ty(&field.ty), refused) {
                worked.push((preview_index, prop.prop, preview.file, prop.value.span, done, ty));
            }
        }
    }
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    if worked.is_empty() {
        return Ok(results);
    }
    let rows: Vec<DeriveId> = {
        let strings = &emit.strings;
        meter
            .each(worked.iter())
            .map(|(_, _, _, _, done, ty)| emit.b.derive(PREVIEW_VALUE, *ty, |e| done.replay(e, strings, &meter)))
            .collect()
    };
    let builder = core::mem::replace(&mut emit.b, Builder::new("", "", 0));
    let tables = builder.finish();
    let table_summary = PlanTableSummary::from_tables(&tables, emit.meter);
    let plan = match Plan::load_for_budget(tables, &Provides::nothing(), program.budget) {
        Ok(plan) => plan,
        Err(LoadError::Malformed(malformed)) if past(malformed.problem).is_some() => {
            let first = program.previews.first().map_or((FileId(0), Span::new(Pos::new(1, 1), Pos::new(1, 1))), |p| (p.file, p.span));
            emit.at = first;
            let limits = primer_plan::PlanLimits::for_budget(program.budget);
            let message = too_large(&malformed, past(malformed.problem).unwrap_or_default(), limits, Some(&table_summary), None);
            let _ = emit.refuse_here(ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
            return Err(emit.refusals_found());
        }
        Err(error) => {
            let _ = emit.fault(&format!("the probe plan its preview values are worked out over does not load: {error:?}"));
            return Err(emit.refusals_found());
        }
    };
    for ((preview_index, prop, file, span, _, _), row) in meter.each(worked.iter().zip(rows)) {
        emit.at = (*file, *span);
        let Some(body) = plan.tables().derives.get(usize::try_from(row.0).unwrap_or(usize::MAX)).map(|derive| derive.body) else {
            let _ = emit.fault("a preview value's row the probe does not hold");
            continue;
        };
        match nux_machine::value_at_start(&plan, body) {
            Ok(value) => {
                if let Some(bucket) = results.get_mut(*preview_index) {
                    bucket.push((*prop, value));
                }
            }
            Err(trip) => {
                let message = format!("this preview value cannot be worked out when the file compiles: {}", trip.kind.sentence());
                emit.meter.charge(message.len());
                let _ = emit.refuse_here(ids::PREVIEW_VALUE, message, ids::PREVIEW_VALUE.remedy());
            }
        }
    }
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    Ok(results)
}

/// Builds one recording component's standalone artboard in an isolated
/// [`Emit`] and [`Builder`] sharing the compile's bounded [`Meter`],
/// guaranteeing that zero bytes of the shipped plan, server program, scene, or
/// names are affected while bounding total work across all recordings.
pub(super) fn emit_recording_artboard(
    program: &Checked,
    header: &Header<'_>,
    meter: &Meter,
    comp_index: usize,
    tags: &mut [recording::RecordingTag],
) -> Result<recording::RecordingArtboard, Refused> {
    let Some(recording_component) = program.components.get(comp_index) else {
        return Ok(recording::RecordingArtboard::default());
    };
    let _phase = meter.enter_phase(WorkPhase::EmitRecordings);
    let _scope = meter.enter_span(recording_component.file.0, recording_component.span);
    // Charge the program-sized tables that `Emit::new` and this function
    // allocate per recording before allocating them, so many recordings in one
    // compile cannot multiply unmetered setup work.
    meter.charge(
        program
            .enums
            .len()
            .saturating_add(program.shapes.len())
            .saturating_add(program.facts.len())
            .saturating_add(program.externs.len())
            .saturating_add(program.sends.len())
            .saturating_add(program.components.len().saturating_mul(2))
            .saturating_add(program.keyframes.len()),
    );
    if meter.out() {
        return Err(out_of_work(program, meter));
    }
    let lowered = slots::lower(program, meter);
    let program = lowered.as_ref();
    let mut emit = Emit::new(program, header, meter);
    emit.unlowered = program;
    emit.for_recording = true;
    // Emit any non-recording components used by this recording first, in
    // dependency order, then the recording component itself.
    let mut direct_uses = emit.uses_of(comp_index);
    direct_uses.reverse(); // restore view order for `used_first`
    let (deps, mut dep_used) = emit.used_first(&direct_uses);
    for &d in meter.each(&direct_uses) {
        if let Some(slot) = dep_used.get_mut(d) {
            *slot = true;
        }
    }
    let mut all_indices = deps;
    all_indices.push(comp_index);

    // Standalone recording artboards run on the command route (`components_in_file = false`),
    // emitting a standalone encoded command-view `Plan` with zero `.riv` bytes.
    emit.decide_made_and_placed();

    // Evaluate worked frame values for keyframes blocks referenced by these components.
    let mut blocks = vec![false; program.keyframes.len()]; // unmetered: one per block
    for &idx in meter.each(&all_indices) {
        if let Some(comp) = program.components.get(idx) {
            emit.mark_component_keyframes(comp, &mut blocks);
        }
    }
    emit.evaluate_frame_values(&blocks);

    let inherited_needs = emit.decide_inherited(&all_indices);
    for &idx in meter.each(&all_indices) {
        let Some(component) = program.components.get(idx) else { continue };
        let used = if idx == comp_index { false } else { dep_used.get(idx).copied().unwrap_or(true) };
        emit.emit_component(
            idx,
            component,
            used,
            inherited_needs.get(idx).copied().unwrap_or_default(),
        );
    }
    let Some(rec_component) = emit.components.get(comp_index).copied().flatten() else {
        if emit.meter.out() {
            return Err(emit.out_of_work());
        }
        if emit.stopped() {
            return Err(emit.refusals_found());
        }
        let _ = emit.faulted(None, "a recording component with no plan row");
        return Err(emit.refusals_found());
    };
    let names = emit.b.scene_names();
    let scene = emit.recording_scene(tags);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    if emit.stopped() {
        return Err(emit.refusals_found());
    }
    emit.meter.charge(emit.ops);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    let builder = core::mem::replace(&mut emit.b, Builder::new("", "", 0));
    let mut tables: Tables = builder.finish();
    emit.mark_holders(&mut tables);
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    let provides = emit.provides(&tables);
    let limits = primer_plan::PlanLimits::for_budget(program.budget);
    let table_summary = PlanTableSummary::from_tables(&tables, emit.meter);
    let loaded = nux_machine::load_plan_with_limits(tables, &provides, limits)
        .map_err(|error| emit.load_refused(&error, Some(&table_summary)))?;
    let plan = primer_plan::encode_plan(loaded.tables()).map_err(|error| {
        let _ = emit.faulted(None, &format!("a recording artboard's plan could not be encoded: {error}"));
        emit.refusals_found()
    })?;
    emit.meter.charge(plan.len());
    if emit.meter.out() {
        return Err(emit.out_of_work());
    }
    Ok(recording::RecordingArtboard {
        name: format!("rec_{}", recording_component.name.text),
        component: rec_component,
        plan,
        assets: scene.assets,
        names,
    })
}

pub(super) fn out_of_work(program: &Checked, meter: &Meter) -> Refused {
    let root_file = program.components.get(program.root.0).map_or(FileId(0), |root| root.file);
    let (file_idx, at) = match meter.exhausted_scope() {
        Some(scope) if program.files.get(scope.file).is_some() => (scope.file, scope.span),
        _ => (root_file.0, WHOLE_FILE),
    };
    let path = program.files.get(file_idx).map_or("", |file| file.path.as_str());
    let work = meter.work();
    let phase = meter.exhausted_phase().label();
    let top = meter.top_phases_summary(3);
    let breakdown = if top.is_empty() { String::new() } else { format!(" (top phases: {top})") };
    let message = format!(
        "writing this program's plan ran out of work in phase `{phase}` ({} of {} work units allowed for {} bytes{breakdown}): a plan's builder looks each name up in all the names before it, so very many names, rows or values cost more than the program's size allows",
        work.spent,
        work.budget,
        program.bytes
    );
    Refused { ran_out: true, ..ids::alone(ids::LIMIT_WORK, path, at, message, ids::LIMIT_WORK.remedy(), Stage::Writing) }
}

impl<'p> Emit<'p> {
    fn new(program: &'p Checked, header: &Header<'_>, meter: &'p Meter) -> Self {
        let mut b = Builder::new(header.app, header.experience, header.version);
        let mut strings = Strings::default();
        for name in [header.app, header.experience] { // unmetered: two names
            let id: StrId = b.string(name);
            strings.known.insert(name.to_string(), id);
        }
        meter.charge(header.app.len().saturating_add(header.experience.len()));
        let root_file = program.components.get(program.root.0).map_or(FileId(0), |root| root.file);
        let start = Span::new(Pos::new(1, 1), Pos::new(1, 1));
        let (device_shape, uses_device_supports_haptics) = device_supports_haptics_analysis(program, meter);
        let (haptic_actions, haptic_props) = haptic_prepare_analysis(program, meter);
        Self {
            program,
            unlowered: program,
            b,
            types: types::Types::new(program.enums.len(), program.shapes.len(), program.tagged_enums.len()),
            meter,
            strings: RefCell::new(strings),
            hosts: known::Hosts::default(),
            refusals: Vec::new(),
            faults: Vec::new(),
            at: (root_file, start),
            depth: 0,
            waiting_level: 0,
            line: None,
            inlined: 0,
            slots: Vec::new(),
            mutations: Vec::new(),
            modes: Vec::new(),
            reads: Vec::new(),
            media_derives: Vec::new(),
            lets: Vec::new(),
            views_name: meter.each(&program.matched).any(Option::is_some),
            in_reach: Vec::new(),
            hoisting: 0,
            case_names: RefCell::new(Vec::new()),
            derives: Vec::new(),
            facts: vec![FactRow::NotMade; program.facts.len()], // unmetered: one for each fact declared
            timed: Vec::new(),
            externs: vec![None; program.externs.len()], // unmetered: one for each extern declared
            rows: BTreeMap::new(),
            performed: Vec::new(),
            starting: Vec::new(),
            waiting: Vec::new(),
            frame_values: HashMap::new(),
            unplayed_frames: false,
            places: Vec::new(),
            host_names: BTreeMap::new(),
            holders: None,
            sends: vec![None; program.sends.len()], // unmetered: one for each send declared
            components: vec![None; program.components.len()], // unmetered: one for each component declared
            router_slot: None,
            expected_saved: Vec::new(),
            stack_routes: Vec::new(),
            later: Vec::new(),
            later_by_key: BTreeMap::new(),
            later_labels: BTreeMap::new(),
            homed: 0,
            ops: 0,
            view_objects: HashMap::new(),
            view_made: HashMap::new(),
            for_recording: false,
            components_made_flags: Vec::new(),
            placed_uses: std::collections::HashSet::default(),
            placed_site_hidden: Vec::new(),
            flight_keys: Vec::new(),
            inherited_props: vec![InheritedProps::default(); program.components.len()], // unmetered: one per component
            view_regions: HashMap::new(),
            view_fors: HashMap::new(),
            view_uses: HashMap::new(),
            view_slot_fills: HashMap::new(),
            view_slot_fills_by_span: HashMap::new(),
            emitted_to_checked: HashMap::new(),
            slot_lowered: slots::LoweredInfo::default(),
            view_children: HashMap::new(),
            view_taps: HashMap::new(),
            viewed: Vec::new(),
            mapped: Vec::new(),
            device_shape,
            uses_device_supports_haptics,
            haptic_actions,
            haptic_props,
        }
    }

    /// Fields to emit for `shape`: omits trailing `supportsHaptics` from `nux/app`'s
    /// `Device` shape when the program never reads `device.supportsHaptics`, keeping
    /// non-haptic Experiences Stage-A v33 encodable.
    pub(super) fn shape_fields_for<'f>(&self, shape: ShapeId, fields: &'f [FieldDecl]) -> &'f [FieldDecl] {
        if self.device_shape == Some(shape) && !self.uses_device_supports_haptics && fields.len() > 3 {
            fields.get(..3).unwrap_or(fields)
        } else {
            fields
        }
    }

    /// Whether any `press=` or `change=` handler on `element` in `decl`
    /// transitively executes `Step::Haptic` (driving `LayoutCssStyle.hapticPrepare`).
    pub(super) fn element_haptic_prepare(&self, decl: &ComponentDecl, element: &ElementDecl) -> bool {
        let Some(comp_idx) = self.meter.each(&self.program.components).position(|c| core::ptr::eq(c, decl)) else {
            return false;
        };
        let check_press = |press: &Press| match press {
            Press::Action { action, .. } => self.haptic_actions.get(comp_idx).and_then(|a| a.get(*action)).copied().unwrap_or(false),
            Press::Prop { prop, .. } => self.haptic_props.get(comp_idx).and_then(|p| p.get(*prop)).copied().unwrap_or(false),
        };
        element.press.as_ref().is_some_and(check_press)
            || element.toggle.as_ref().and_then(|t| t.change.as_ref()).is_some_and(check_press)
            || element.slider.as_ref().and_then(|s| s.change.as_ref()).is_some_and(check_press)
            || element.select.as_ref().and_then(|s| s.change.as_ref()).is_some_and(check_press)
            || element.input.as_ref().and_then(|i| i.change.as_ref()).is_some_and(check_press)
            || element.scroll.as_ref().and_then(|s| s.change.as_ref()).is_some_and(check_press)
    }

    /// Whether `checked` carries screen-level `move` flight keys.
    pub(super) fn component_has_flight_keys(&self, checked: crate::checked::ComponentId) -> bool {
        self.flight_keys.get(checked.0).is_some_and(|keys| !keys.is_empty())
    }

    /// Screen-level `move` flight key of `id` in `checked`, if any.
    pub(super) fn component_flight_key(&self, checked: crate::checked::ComponentId, id: &str) -> Option<u32> {
        self.meter.charge(1);
        self.flight_keys.get(checked.0).and_then(|keys| keys.get(id).copied())
    }

    /// The meter, apart from the emitter that holds it.
    pub(super) fn m(&self) -> &'p Meter {
        self.meter
    }

    fn root(&self) -> Option<&'p ComponentDecl> {
        self.program.components.get(self.program.root.0)
    }

    pub(super) fn root_index(&self) -> Option<usize> {
        Some(self.program.root.0)
    }

    fn root_cx(&self, at: At) -> Cx<'p> {
        let file = self.root().map_or(FileId(0), |root| root.file);
        Cx { at, component: self.root_index(), frame: None, params: Vec::new(), held: Vec::new(), file }
    }

    // ---- Refusals ------------------------------------------------------------

    /// Refuses the code being written, where it was written, with what to
    /// do about it there.
    pub(super) fn refuse_here(&mut self, kind: Kind, message: String, fix: Remedy) -> Stop {
        let (file, at) = self.at;
        let found = Raised::new(file.0, at, kind, message, fix);
        self.meter.charge(found.allocated().saturating_add(1));
        self.refusals.push(found);
        Stop
    }

    /// Something the checker should have refused, or that cannot happen: a
    /// fault of the compiler's own, where the code being written was
    /// written. It stops the code as a refusal does.
    pub(super) fn fault(&mut self, detail: &str) -> Stop {
        let (file, at) = self.at;
        self.faulted(Some((file.0, at)), detail)
    }

    /// A fault met where the emitter was writing nothing of the source.
    fn faulted(&mut self, place: Option<(usize, Span)>, detail: &str) -> Stop {
        self.meter.charge(detail.len().saturating_add(1));
        self.faults.push(Faulted { place, detail: detail.to_string() });
        Stop
    }

    /// Whether anything was refused, or a fault met.
    pub(super) fn stopped(&self) -> bool {
        !self.refusals.is_empty() || !self.faults.is_empty()
    }

    /// Something past one of the compiler's or the plan's limits, refused
    /// with that limit's `kind` where it is written.
    pub(super) fn too_large(&mut self, kind: Kind, message: &str) -> Stop {
        self.refuse_here(kind, message.to_string(), kind.remedy())
    }

    /// A type as the language writes it, for a message.
    pub(super) fn show(&self, ty: &Ty) -> String {
        let program = self.program;
        match ty {
            Ty::Number => words::NUMBER.to_string(),
            Ty::Boolean => words::BOOLEAN.to_string(),
            Ty::Text => words::STRING.to_string(),
            Ty::Duration => words::DURATION.to_string(),
            Ty::Moment => words::MOMENT.to_string(),
            Ty::Enum(of) => {
                let members = program.written(*of);
                let members: Vec<String> = self
                    .m()
                    .each(members)
                    .map(|member| {
                        self.m().charge(member.len());
                        words::quoted(member).unwrap_or_default()
                    })
                    .collect();
                format!("{}{}{}{}", words::ENUM, words::ENUM_OPEN, members.join(", "), words::ENUM_CLOSE) // unmetered: each member charged as it is quoted
            }
            Ty::Shape(of) => program.shapes.get(of.0).map_or(words::SHAPE, |s| s.name.text.as_str()).to_string(),
            Ty::TaggedEnum(of) => program.tagged_enums.get(of.0).map_or(words::ENUM, |e| e.name.text.as_str()).to_string(),
            Ty::List(inner) => format!("{}{}{}", self.show(inner), words::OPEN_LIST, words::CLOSE_LIST),
            Ty::Optional(inner) => format!("{}{}{}{}", words::OPTION, words::ENUM_OPEN, self.show(inner), words::ENUM_CLOSE),
            Ty::Map { key, value } => {
                let Key::Enum(of) = key;
                let key = self.show(&Ty::Enum(*of));
                format!("{}{}{key}{} {}{}", words::MAP, words::OPEN, words::COMMA, self.show(value), words::CLOSE)
            }
            Ty::Action(_) => words::ACTION.to_string(),
            Ty::Router => "router".to_string(),
            Ty::Place => "place".to_string(),
            Ty::Entry => "entry".to_string(),
            Ty::Params => "params".to_string(),
            Ty::Stated => "a shape the call states".to_string(),
            Ty::Refused => words::REST.to_string(),
        }
    }

    // ---- Names ---------------------------------------------------------------

    /// Each name a builder row is about to add to the string pool, added
    /// now in the same order, so the emitter knows the pool, and charged
    /// for the builder's search of it: once to add it here, once when the
    /// row looks it up.
    pub(super) fn names(&mut self, names: &[&str]) {
        for name in self.m().each(names) {
            let mut strings = self.strings.borrow_mut();
            let pool = strings.known.len();
            self.meter.charge(scan(pool, name.len()));
            if !strings.known.contains_key(*name) {
                self.meter.charge(scan(pool, name.len()));
                let id = self.b.string(name);
                strings.known.insert((*name).to_string(), id);
            }
        }
    }

    /// The name the plan gives the `index`th value an action prop hands
    /// over, or an action made for a request takes: the source names none.
    ///
    /// PROVISIONAL, UNIV-6445: its position, written out.
    fn value_name(index: usize) -> String {
        index.to_string()
    }

    /// Each type of `takes` made, and named by its position.
    fn positional<T: std::borrow::Borrow<Ty>>(&mut self, takes: &[T]) -> Result<(Vec<String>, Vec<primer_plan::TypeId>), Stop> {
        let mut names = Vec::new();
        let mut types = Vec::new();
        for (index, ty) in self.m().each(takes.iter().enumerate()) {
            names.push(Self::value_name(index));
            types.push(self.ty(ty.borrow())?);
        }
        Ok((names, types))
    }

    // ---- Rows made when first needed ------------------------------------------

    /// What a call of a declaration with `parameters` hands, by its
    /// `arguments` ([`Stated`]). A parameter with no type takes the type of
    /// the value handed it, one of the shapes the declaration's calls hand
    /// it (`handed`, [`crate::checked::Handed`]), and one the call leaves
    /// out is not in its row.
    pub(super) fn stated(&mut self, parameters: &'p [FieldDecl], handed: &crate::checked::Handed, arguments: &'p [Argument]) -> Result<Stated<'p>, Stop> {
        let values = self.by_parameter(arguments, parameters.len())?;
        let mut out = Stated { values: Vec::new(), types: Vec::new(), shapes: Vec::new() };
        for (index, (parameter, value)) in self.m().each(parameters.iter().zip(values).enumerate()) {
            if !parameter.ty.stated() {
                out.values.push(value);
                out.types.push(&parameter.ty);
                continue;
            }
            match value {
                Some(value) => {
                    let shape = self.m().each(handed.of(index)).find(|shape| value.ty == Ty::Shape(*shape));
                    let Some(shape) = shape else {
                        return Err(self.fault("a value handed to a parameter with no type that is not a shape the checker found its calls hand it (`call.shape_needed`)"));
                    };
                    out.shapes.push(Some(shape));
                    out.values.push(Some(value));
                    out.types.push(&value.ty);
                }
                None => out.shapes.push(None),
            }
        }
        Ok(out)
    }

    /// The rows made of the declaration `of` `index` ([`Emit::extern_for`])
    /// whose calls stated `shape` for its parameter `parameter`, one with no
    /// type: the rows a send that carried that shape there went through.
    pub(super) fn rows_stating(&mut self, of: Named, index: usize, parameter: usize, shape: ShapeId) -> Result<Vec<ExternId>, Stop> {
        let program = self.program;
        let parameters = match of {
            Named::Extern => program.externs.get(index).map(|declared| &declared.parameters),
            Named::Send => program.sends.get(index).map(|declared| &declared.parameters),
        };
        let Some(parameters) = parameters else {
            return Err(self.fault("a declaration the program does not declare"));
        };
        // Its place among the parameters with no type, as a row's key
        // lists the shapes they are stated as.
        let Some(at) = parameters.get(..parameter).map(|before| self.m().each(before).filter(|parameter| parameter.ty.stated()).count()) else {
            return Err(self.fault("a parameter past the declaration's"));
        };
        Ok(self
            .m()
            .each(self.rows.iter())
            .filter(|((named, row_of, stated), _)| *named == of && *row_of == index && stated.get(at).copied().flatten() == Some(shape))
            .map(|(_, id)| *id)
            .collect())
    }

    /// The plan's row for a call of a declaration, the program's extern or
    /// send `index` as `of` says, that states `stated` for its parameters
    /// with no type, in order: the shape each is handed, or none where the
    /// call leaves it out ([`Emit::stated`]). The one place the row for a
    /// call is chosen, made the first time a line calls it so. A
    /// declaration has one row for each list of shapes its calls state,
    /// keyed by the shapes themselves and never by their fields: two calls
    /// that state one shape share a row, and two shapes with the same
    /// fields are two rows. Its rows share its name, place and who answers
    /// it, and differ in their parameters: one with no type is a field of
    /// the shape the call stated, and one the call leaves out is not there.
    /// A declaration whose parameters all have types has one row.
    pub(super) fn extern_for(&mut self, of: Named, index: usize, stated: &[Option<ShapeId>]) -> Result<ExternId, Stop> {
        let key = (of, index, stated.to_vec()); // unmetered: one shape for each parameter, charged with the find below
        self.meter.charge(code::find(self.rows.len(), stated.len().saturating_add(1)));
        if let Some(id) = self.rows.get(&key) {
            return Ok(*id);
        }
        let program = self.program;
        let (name, parameters, side, answer, steps) = match of {
            Named::Extern => {
                let Some(declared) = program.externs.get(index) else {
                    return Err(self.fault("a send with an answer type the program does not declare"));
                };
                let answer = Some((declared.answer.as_ref(), declared.source));
                (&declared.name.text, &declared.parameters, declared.place, answer, StepsOf::Extern(crate::checked::ExternId(index)))
            }
            Named::Send => {
                let Some(declared) = program.sends.get(index) else {
                    return Err(self.fault("a send the program does not declare"));
                };
                (&declared.name.text, &declared.parameters, declared.place, None, StepsOf::Send(crate::checked::SendId(index)))
            }
        };
        self.one_name(of, index, name)?;
        let mut taken: Vec<(&'p str, Ty)> = Vec::new();
        let mut shapes = stated.iter(); // unmetered: walked beside the parameters below
        for parameter in self.m().each(parameters) {
            let ty = if parameter.ty.stated() {
                match shapes.next().copied().flatten() {
                    Some(shape) => Ty::Shape(shape),
                    None => continue,
                }
            } else {
                parameter.ty.clone()
            };
            taken.push((parameter.name.text.as_str(), ty));
        }
        let parameters = self.field_types(taken.iter().map(|(name, ty)| (*name, ty)))?; // unmetered: `field_types` walks it through the meter
        // The answer's type is made before the row's names, so a plan's
        // strings keep the order they had before a call could state a
        // shape.
        let answer = match answer {
            Some((Some(answer), source)) => Some((Some(self.ty(answer)?), source)),
            Some((None, source)) => Some((None, source)),
            None => None,
        };
        let mut names: Vec<&str> = vec![name.as_str()];
        names.extend(self.m().each(&parameters).map(|(name, _)| *name));
        self.names(&names);
        self.shape_row_made();
        let place = match side {
            Side::Client | Side::Web => Place::Client,
            Side::Server => Place::Server,
        };
        let id = match answer {
            Some((Some(answer), true)) => self.b.declare_source(name, &parameters, place, answer),
            Some((None, true)) => self.b.declare_untyped_source(name, &parameters, place),
            Some((Some(answer), false)) => self.b.declare_answered(name, &parameters, place, answer),
            Some((None, false)) => return Err(self.fault("a send into a mutation with no answer type")),
            None => self.b.declare_told(name, &parameters, place),
        };
        self.answered_by(id, steps)?;
        self.places.push(place);
        self.rows.insert(key, id);
        let first = match of {
            Named::Extern => self.externs.get_mut(index),
            Named::Send => self.sends.get_mut(index),
        };
        if let Some(slot) = first.filter(|slot| slot.is_none()) {
            *slot = Some(id);
            // The host performs a declaration by its name and place, once
            // however many rows it has.
            if answer.is_some() {
                self.performed.push((name.clone(), place));
            }
        }
        Ok(id)
    }

    /// Who answers the declaration `of`, written on its row `id`: the one
    /// answer for both plans, since each writes its rows through
    /// [`Emit::extern_for`]. A library Nuxie ships
    /// declares it, named by the path a `use` names it by; or it is a
    /// `server` line with steps beneath it, which Nuxie's server runs; or
    /// the app answers it, its code on her phone for a `client` line and
    /// its own server for a `server` line. The checker refuses steps
    /// beneath a `client` line (`steps.place`), so meeting them is a fault.
    fn answered_by(&mut self, id: ExternId, of: StepsOf) -> Gen {
        let program = self.program;
        let declared = match of {
            StepsOf::Extern(ext) => program
                .externs
                .get(ext.0)
                .map(|declared| (declared.file, declared.place, declared.needs.as_ref())),
            StepsOf::Send(send) => program
                .sends
                .get(send.0)
                .map(|declared| (declared.file, declared.place, declared.needs.as_ref())),
        };
        let Some((file, place, needs)) = declared else {
            return Err(self.fault("a row for a declaration the program does not declare"));
        };
        if let Some(library) = program.files.get(file.0).filter(|file| file.is_library()) {
            self.names(&[library.path.as_str()]);
            self.b.answered_by_library(id, &library.path);
            return Ok(());
        }
        let steps = self.m().each(&program.steps).any(|decl| decl.of == of);
        if let Some(target) = needs.and_then(|n| n.function_target()) {
            if steps || place != Side::Server {
                return Err(self.fault("a function-targeted extern must run on the server without inline steps"));
            }
            self.names(&[target.tool_handle.as_str(), target.function_name.as_str()]);
            self.b.answered_by_function(id, &target.tool_handle, &target.function_name);
            return Ok(());
        }
        let by = match (steps, place) {
            (false, _) => AnsweredBy::App,
            (true, Side::Server) => AnsweredBy::Steps,
            (true, Side::Client | Side::Web) => return Err(self.fault("steps beneath a `client` line, which the checker refuses (`steps.place`)")),
        };
        self.b.answered_by(id, by);
        Ok(())
    }

    /// Refuses a second declaration of a send, of either kind, under a
    /// name the plan has already given one declared in another file: the
    /// host performs an extern, is sent a send, and finds the entry of the
    /// server program that answers one by its name alone, so two
    /// declarations of one name would be one to the host. Neither is
    /// renamed. The message names the other declaration of the name whose
    /// file comes first in path order, whatever order the files were
    /// handed in, looked up in an index of every name made at the first
    /// refusal, so very many refusals walk the declarations once.
    fn one_name(&mut self, named: Named, index: usize, name: &'p str) -> Gen {
        let program = self.program;
        let externs = program.externs.len();
        let (key, file, place) = match named {
            Named::Extern => {
                let Some(declared) = program.externs.get(index) else { return Ok(()) };
                (index, declared.file, declared.place)
            }
            Named::Send => {
                let Some(declared) = program.sends.get(index) else { return Ok(()) };
                (externs.saturating_add(index), declared.file, declared.place)
            }
        };
        let host_key = host_name_key(program, file, place, name);
        self.meter.charge(code::find(self.host_names.len(), host_key.len()));
        let first = *self.host_names.entry(host_key).or_insert(key);
        if first == key {
            return Ok(());
        }
        let path_of = move |file: FileId| program.files.get(file.0).map_or(words::REST, |file| file.path.as_str());
        // The declarations are walked once, at the first refusal, and
        // each refusal looks its key up.
        let meter = self.m();
        // The word that declared it, as written.
        let word = match named {
            Named::Extern => program.externs.get(index).map_or(words::SEND, |declared| words::sent_word(declared.source)),
            Named::Send => words::SEND,
        };
        let holders = self.holders.get_or_insert_with(|| {
            let declared = program
                .externs
                .iter() // unmetered: `first_two` walks it through the meter
                .map(|other| (host_name_key(program, other.file, other.place, other.name.text.as_str()), other.file));
            let told = program
                .sends
                .iter() // unmetered: `first_two` walks it through the meter
                .map(|other| (host_name_key(program, other.file, other.place, other.name.text.as_str()), other.file));
            first_two(meter, declared.chain(told), path_of)
        });
        meter.charge(code::find(holders.len(), host_key.len()));
        let other = holders.get(&host_key).and_then(|two| two.iter().flatten().find(|(at, _)| *at != key).copied()); // unmetered: two at most
        let path = other.map_or(words::REST, |(_, file)| path_of(file));
        let message = format!(
            "the host knows a `{word}` by its name alone, and `{name}` is also declared in `{path}`: rename one of them"
        );
        // The other declaration, as another place.
        let other_at = other.and_then(|(at, file)| {
            let declared = match at.checked_sub(externs) {
                None => program.externs.get(at).map(|other| other.name.span),
                Some(told) => program.sends.get(told).map(|other| other.name.span),
            };
            declared.map(|span| Seen { file: file.0, at: span, note: format!("`{name}` is also declared here") })
        });
        let stop = self.refuse_here(ids::HOST_ONE_NAME, message, ids::HOST_ONE_NAME.remedy());
        if let (Some(seen), Some(found)) = (other_at, self.refusals.last_mut()) {
            found.also.push(seen);
        }
        Err(stop)
    }

    /// Whether a declaration row runs on the client.
    fn runs_on_client(&self, ext: ExternId) -> bool {
        self.places.get(ext.0 as usize).is_some_and(|place| *place == Place::Client)
    }

    /// The derive row for a `derive` outside any component that the
    /// root's code reads, made the first time one is read: its value
    /// written once, in the root's code, in the file it is declared in.
    /// A derive row reads only rows made before it, and every fact it
    /// reads is made while its value is written, before it is.
    pub(super) fn fact_row(&mut self, fact: usize) -> Result<DeriveId, Stop> {
        match self.facts.get(fact).copied() {
            Some(FactRow::Made(id)) => return Ok(id),
            Some(FactRow::Refused) => return Err(Stop),
            Some(FactRow::Making) => return Err(self.fault("a derive outside any component that reads itself")),
            Some(FactRow::NotMade) => {}
            None => return Err(self.fault("a fact the program does not declare")),
        }
        let program = self.program;
        let Some(declared) = program.facts.get(fact) else {
            return Err(self.fault("a fact the program does not declare"));
        };
        if let Some(state) = self.facts.get_mut(fact) {
            *state = FactRow::Making;
        }
        let reader = self.at;
        self.at = (declared.file, declared.name.span);
        let cx = Cx { at: At::Root, component: self.root_index(), frame: None, params: Vec::new(), held: Vec::new(), file: declared.file };
        let mut code = Code::new(self.program, self.meter);
        code.watch();
        let written = self.expr_as(&mut code, &cx, &declared.value, &declared.ty);
        let refused = written.is_err();
        let timed = code.top_timed();
        let done = self.finished(code, written, Leaves::Value(&declared.ty));
        let ty = self.ty(&declared.ty);
        self.at = reader;
        let made = match ty {
            Ok(ty) if !refused => {
                self.names(&[declared.name.text.as_str()]);
                let (strings, meter) = (&self.strings, self.meter);
                // A fact keeps the moment it last became true, which
                // `since` reads.
                let id = if declared.ty == Ty::Boolean {
                    self.b.derive_fact(&declared.name.text, |e| done.replay(e, strings, meter))
                } else {
                    self.b.derive(&declared.name.text, ty, |e| done.replay(e, strings, meter))
                };
                self.timed.push(timed);
                FactRow::Made(id)
            }
            _ => FactRow::Refused,
        };
        if let Some(state) = self.facts.get_mut(fact) {
            *state = made;
        }
        match made {
            FactRow::Made(id) => Ok(id),
            _ => Err(Stop),
        }
    }

    /// Whether the derive row `derive` gives a length of time from
    /// `since`, which changes with time.
    pub(super) fn timed(&self, derive: DeriveId) -> bool {
        usize::try_from(derive.0).ok().and_then(|index| self.timed.get(index)).copied().unwrap_or(false)
    }

    /// A root action, by position.
    pub(super) fn root_action(&mut self, action: usize) -> Result<ActionId, Stop> {
        let count = self.root().map_or(0, |root| root.actions.len());
        if action >= count {
            return Err(self.fault("an action the root does not declare"));
        }
        u32::try_from(action).map(ActionId).map_err(|_| self.too_many_actions())
    }

    /// The action made for a request that runs later, taking `takes`.
    pub(super) fn later_action(&mut self, request: &Request, takes: &[&Ty]) -> Result<ActionId, Stop> {
        let key = self.request_structure(request);
        self.meter.charge(code::find(self.later_by_key.len(), key.len()));
        let found = self.later_by_key.get(&key).and_then(|made| {
            self.m().each(made).copied().find(|index| self.later.get(*index).is_some_and(|later| self.same_types(&later.takes, takes)))
        });
        let Some(index) = found else {
            return Err(self.fault("a request that runs later, missed when they were gathered"));
        };
        let count = self.root().map_or(0, |root| root.actions.len());
        u32::try_from(count.saturating_add(index)).map(ActionId).map_err(|_| self.too_many_actions())
    }

    /// The root has more actions than a plan numbers.
    fn too_many_actions(&mut self) -> Stop {
        let message = format!("a program holds at most {} actions, counting each request that runs later, and this one holds more", u32::MAX);
        self.too_large(ids::LIMIT_PLAN, &message)
    }

    /// Refuses a root action handed what a prop gives unless,
    /// after the first `skip` values it takes, it takes exactly those
    /// types: the plan holds an action to the types it is handed, where
    /// the language lets a `T` stand for a `T?`.
    pub(super) fn takes_exactly(&mut self, action: usize, skip: usize, given: &[&Ty]) -> Gen {
        let receives = self.root().and_then(|root| root.actions.get(action)).map(|action| &action.receives);
        let Some(receives) = receives else {
            return Err(self.fault("an action the root does not declare"));
        };
        let rest = receives.get(skip..).unwrap_or(&[]);
        let exact = rest.len() == given.len() && self.m().each(rest.iter().zip(given)).all(|(field, ty)| field.ty == **ty);
        if exact {
            return Ok(());
        }
        let name = self.root().and_then(|root| root.actions.get(action)).map_or("", |action| action.name.text.as_str());
        let message = format!("`{name}` is handed exactly the types given here, so it receives those types, not their optionals");
        Err(self.refuse_here(ids::ACTION_TAKES_EXACTLY, message, ids::ACTION_TAKES_EXACTLY.remedy()))
    }

    /// Whether two lists of types are the same, each type compared in
    /// work its nesting bounds.
    fn same_types(&self, one: &[&Ty], other: &[&Ty]) -> bool {
        one.len() == other.len() && self.m().each(one.iter().zip(other)).all(|(one, other)| one == other)
    }

    // ---- The program ---------------------------------------------------------

    fn program_rows(&mut self) {
        let program = self.program;
        let Some(root) = self.root() else {
            let _ = self.faulted(None, "a program with no root");
            return;
        };
        self.b.needs_server(program.needs_server);
        if let Some(prop) = root.props.first() {
            self.at = (root.file, prop.span);
            let _ = self.refuse_here(ids::ROOT_PROPS, "the program's root is presented by nothing, so nothing gives it props".to_string(), ids::ROOT_PROPS.remedy());
        }
        self.gather_later(root);
        let steps: [(WorkPhase, fn(&mut Self, &'p ComponentDecl)); 10] = [
            (WorkPhase::EmitValues, Self::root_values),
            (WorkPhase::EmitComponents, Self::other_components),
            (WorkPhase::EmitRoutes, Self::stack_rows),
            (WorkPhase::EmitScene, Self::moved_boxes),
            (WorkPhase::EmitActions, Self::action_rows),
            (WorkPhase::EmitRoutes, Self::fills),
            (WorkPhase::EmitValues, Self::task_rows),
            (WorkPhase::EmitValues, Self::hearing_rows),
            (WorkPhase::EmitValues, Self::rest_rows),
            (WorkPhase::EmitScene, Self::frame_values),
        ];
        for (phase, step) in steps { // unmetered: ten parts, each charging its own work
            if self.meter.out() {
                return;
            }
            let _guard = self.meter.enter_phase(phase);
            step(self, root);
        }
    }

    /// Finds every request that runs later, before any action is made, so
    /// each made for one follows the root's actions in the order first
    /// written: in the actions' calls, then the stack's rows.
    fn gather_later(&mut self, root: &'p ComponentDecl) {
        let program = self.program;
        for action in self.m().each(&root.actions) {
            self.gather_steps(&action.steps);
        }
        let stack = root.router.iter().flat_map(|router| router.routes.iter().map(|route| (route.component, &route.fills))); // unmetered: walked through `each` below
        for (component, fills) in self.m().each(stack) {
            let props = program.components.get(component.0).map(|component| &component.props);
            for (fill, prop) in self.m().each(fills.iter().zip(props.into_iter().flatten())) {
                if let (Fill::Request { request, .. }, Ty::Action(takes)) = (fill, &prop.ty) {
                    let takes: Vec<&'p Ty> = self.m().each(takes).collect();
                    self.gather(request, takes);
                }
            }
        }
    }

    fn gather_steps(&mut self, steps: &'p [Step]) {
        for step in self.m().each(steps) {
            match step {
                Step::If { then, otherwise, .. } => {
                    self.gather_steps(then);
                    if let Some(otherwise) = otherwise {
                        self.gather_steps(otherwise);
                    }
                }
                Step::Match { cases, .. } => {
                    for case in self.m().each(cases) {
                        self.gather_steps(&case.steps);
                    }
                }
                Step::Assign { .. }
                | Step::Request { .. }
                | Step::SendInto { .. }
                | Step::Clear { .. }
                | Step::Let { .. }
                | Step::Send { .. }
                | Step::Action { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {}
            }
        }
    }

    /// One action for each request, by its structure with every name
    /// resolved, and the types it takes. Its label is the request as
    /// written; a label already given to another such action is followed
    /// by ` #n`, its count among them. A request as written never ends in
    /// a digit (it ends in `)` or is a word), so a label with a count is no
    /// other label, and every action's label is its own.
    fn gather(&mut self, request: &'p Request, takes: Vec<&'p Ty>) {
        let key = self.request_structure(request);
        self.meter.charge(code::find(self.later_by_key.len(), key.len()));
        let made = self.later_by_key.get(&key).is_some_and(|made| {
            self.m().each(made).any(|index| self.later.get(*index).is_some_and(|later| self.same_types(&later.takes, &takes)))
        });
        if made {
            return;
        }
        let index = self.later.len();
        let base = self.request_name(request);
        self.meter.charge(code::find(self.later_labels.len(), base.len()));
        let given = self.later_labels.entry(base.clone()).or_insert(0);
        *given = given.saturating_add(1);
        let name = if *given == 1 { base } else { format!("{base} #{given}") };
        // The key and the label are each kept once more.
        self.meter.charge(key.len().saturating_add(name.len()));
        self.later_by_key.entry(key).or_default().push(index);
        self.later.push(Later { name, takes, request });
    }

    /// Each root state a slot and each root derive a derive row, in the
    /// checker's order.
    fn root_values(&mut self, root: &'p ComponentDecl) {
        // Each mutation's row first: a derive may read one.
        for mutation in self.m().each(&root.mutations) {
            self.at = (root.file, mutation.span);
            let Ok(ty) = self.ty(&mutation.ty) else { continue };
            // It is read as `T?`, `none` until an answer lands, so a test
            // may expect it `none` with a type the plan has.
            let held = self.answer_held(&mutation.ty, &mutation.name.text);
            if self.ty(&held).is_err() {
                continue;
            }
            let then = match mutation.then.map(|action| self.root_action(action)).transpose() {
                Ok(then) => then,
                Err(Stop) => continue,
            };
            let else_action = match mutation.else_action.map(|action| self.root_action(action)).transpose() {
                Ok(else_action) => else_action,
                Err(Stop) => continue,
            };
            let mode = match mutation.mode {
                None => primer_plan::Mode::Drop,
                Some(crate::syntax::Mode::Latest) => primer_plan::Mode::Newest,
                Some(crate::syntax::Mode::Queue) => primer_plan::Mode::Queue,
                Some(crate::syntax::Mode::Parallel) => primer_plan::Mode::Parallel,
            };
            self.names(&[mutation.name.text.as_str()]);
            let id = self.b.mutation_with_handlers(
                &mutation.name.text,
                ty,
                mode,
                then,
                mutation.then_takes_value,
                else_action,
                mutation.else_takes_failure,
            );
            self.mutations.push(id);
            self.modes.push(mode);
        }
        // Each read's row is made where it is worked out among the derives
        // (`value_order`), so the derives made before it are the ones its
        // `when` and arguments may read, and the derives after it may read
        // it; its `when` and arguments are written after all of them.
        self.reads = self.m().each(&root.reads).map(|_| None).collect();
        self.media_derives = self.m().each(&root.reads).map(|_| None).collect();
        for _ in self.m().each(&root.derives) {
            self.derives.push(None);
        }
        for value in self.m().each(&root.value_order) {
            match *value {
                Value::State(index) if root.router.as_ref().is_some_and(|router| router.state == index) => {
                    // The router: its slot, its types and its start are the
                    // builder's.
                    let Some(state) = root.states.get(index) else { continue };
                    self.at = (root.file, state.span);
                    self.names(&[state.name.text.as_str()]);
                    let slot = self.b.router(&state.name.text);
                    self.router_slot = Some(slot);
                    self.slots.push(slot);
                }
                Value::State(index) => {
                    let Some(state) = root.states.get(index) else { continue };
                    self.at = (root.file, state.span);
                    let cx = self.root_cx(At::Start);
                    let mut code = Code::new(self.program, self.meter);
                    let body = self.expr_as(&mut code, &cx, &state.value, &state.ty);
                    let done = self.finished(code, body, Leaves::Value(&state.ty));
                    let Ok(ty) = self.ty(&state.ty) else { continue };
                    self.names(&[state.name.text.as_str()]);
                    let (strings, meter) = (&self.strings, self.meter);
                    let slot = self.b.slot(&state.name.text, ty, |e| done.replay(e, strings, meter));
                    // `persist`: saved to the server as the person goes,
                    // and marked as the author's, so a copy is given its
                    // value as the server last heard it.
                    if state.persist {
                        self.b.slot_saved(slot).slot_persist(slot);
                    }
                    self.slots.push(slot);
                }
                Value::Derive(index) => {
                    let Some(derive) = root.derives.get(index) else { continue };
                    self.at = (root.file, derive.span);
                    let cx = self.root_cx(At::Root);
                    let mut code = Code::new(self.program, self.meter);
                    code.watch();
                    let body = self.expr_as(&mut code, &cx, &derive.value, &derive.ty);
                    let timed = code.top_timed();
                    let done = self.finished(code, body, Leaves::Value(&derive.ty));
                    let Ok(ty) = self.ty(&derive.ty) else { continue };
                    self.names(&[derive.name.text.as_str()]);
                    let (strings, meter) = (&self.strings, self.meter);
                    let id = self.b.derive(&derive.name.text, ty, |e| done.replay(e, strings, meter));
                    self.timed.push(timed);
                    if let Some(slot) = self.derives.get_mut(index) {
                        *slot = Some(id);
                    }
                }
                Value::Read(index) => {
                    let Some(read) = root.reads.get(index) else { continue };
                    // A count is no read row: it is a fact, made where it is
                    // first read ([`known::Asked::Count`]). A publish-time
                    // media asset is either a constant (no row) or a Level-2
                    // finite-domain lookup emitted as a derive row.
                    if read.count {
                        continue;
                    }
                    if let Some(asset) = &read.media_asset {
                        if let crate::media::MediaAsset::Table { selectors, cases } = asset {
                            self.at = (root.file, read.span);
                            let cx = self.root_cx(At::Root);
                            let mut code = Code::new(self.program, self.meter);
                            code.watch();
                            let body = self.emit_media_table(&mut code, &cx, selectors, cases, &read.ty);
                            let timed = code.top_timed();
                            let done = self.finished(code, body, Leaves::Value(&read.ty));
                            let Ok(ty) = self.ty(&read.ty) else { continue };
                            self.names(&[read.name.text.as_str()]);
                            let (strings, meter) = (&self.strings, self.meter);
                            let id = self.b.derive(&read.name.text, ty, |e| done.replay(e, strings, meter));
                            self.timed.push(timed);
                            if let Some(slot) = self.media_derives.get_mut(index) {
                                *slot = Some(id);
                            }
                        }
                        continue;
                    }
                    self.at = (root.file, read.span);
                    let Some(declared) = self.program.externs.get(read.source.0) else {
                        let _ = self.fault("a source the program does not declare");
                        continue;
                    };
                    let Ok(stated) = self.stated(&declared.parameters, &declared.handed, &read.arguments) else { continue };
                    let Ok(source) = self.extern_for(Named::Extern, read.source.0, &stated.shapes) else { continue };
                    let held = self.answer_held(&read.ty, &declared.name.text);
                    if self.ty(&held).is_err() {
                        continue;
                    }
                    self.names(&[read.name.text.as_str()]);
                    let id = self.b.read_row(&read.name.text, source);
                    // The read's own answer type, written only for a
                    // source that says none.
                    if self.program.externs.get(read.source.0).is_some_and(|declared| declared.answer.is_none()) {
                        let Ok(ty) = self.ty(&read.ty) else { continue };
                        self.b.read_answer(id, ty);
                    }
                    if read.transient {
                        self.b.read_transient(id);
                    }
                    if let Some(retry) = read.retry {
                        self.b.read_retry(id, retry);
                    }
                    if let Some(slot) = self.reads.get_mut(index) {
                        *slot = Some(id);
                    }
                }
            }
        }
        self.read_bodies(root);
        // The reads the server makes ahead of time, in the order of their
        // rows: which they are is the checker's rule (`ReadDecl::prepared`).
        let rows = self.reads.clone();
        let mut prepared: Vec<primer_plan::ReadId> =
            self.m().each(root.reads.iter().zip(rows)).filter_map(|(read, id)| id.filter(|_| read.prepared)).collect();
        prepared.sort_unstable(); // unmetered: at most one for each read, each charged above
        for id in self.m().each(prepared) {
            self.b.prepare(id);
        }
        let rows = self.mutations.clone();
        for (mutation, id) in self.m().each(root.mutations.iter().zip(rows)) {
            if mutation.refreshes.is_empty() {
                continue;
            }
            let held = &self.reads;
            let reads: Vec<primer_plan::ReadId> = self.meter.each(&mutation.refreshes).filter_map(|&read| held.get(read).copied().flatten()).collect();
            self.b.refreshes(id, &reads);
        }
    }

    /// What each read of the root asks its source with, a record of the
    /// source's parameters, and its `when`. Both are read again as time
    /// passes, as a derive is ([`Code::watch`]): a length of time from
    /// `since` handed to the source as it is, or put in a record on the
    /// way to a comparison, is refused where it is written.
    fn read_bodies(&mut self, root: &'p ComponentDecl) {
        let program = self.program;
        let rows = self.reads.clone();
        for (read, id) in self.m().each(root.reads.iter().zip(rows)) {
            let Some(id) = id else { continue };
            self.at = (root.file, read.span);
            let Some(declared) = program.externs.get(read.source.0) else {
                let _ = self.fault("a source the program does not declare");
                continue;
            };
            let cx = self.root_cx(At::Root);
            let mut code = Code::new(program, self.meter);
            code.watch();
            let (count, written) = match self.stated(&declared.parameters, &declared.handed, &read.arguments) {
                Ok(stated) => match self.within(Code::count(stated.types.len())) {
                    Ok(count) => (count, self.asked_with(&mut code, &cx, &declared.name.text, stated)),
                    Err(stop) => (0, Err(stop)),
                },
                Err(stop) => (0, Err(stop)),
            };
            let done = self.finished(code, written, Leaves::Nothing);
            let (strings, meter) = (&self.strings, self.meter);
            self.b.read_arguments(id, count, |e| done.replay(e, strings, meter));
            if let Some(when) = &read.when {
                self.at = (root.file, when.span);
                let mut code = Code::new(program, self.meter);
                code.watch();
                let body = self.expr_as(&mut code, &cx, when, &Ty::Boolean);
                let done = self.finished(code, body, Leaves::Value(&Ty::Boolean));
                let (strings, meter) = (&self.strings, self.meter);
                self.b.read_when(id, |e| done.replay(e, strings, meter));
            }
        }
    }

    /// The values a read asks its source with, one for each parameter of
    /// the source's row the read asks through, in order ([`Stated`]).
    /// A value that changes with time is refused where it is written: the
    /// first such value is where the refusal goes. A record of them too deep
    /// for the machine is refused at the read, as what it hands `source`.
    fn asked_with(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, source: &str, stated: Stated<'p>) -> Gen {
        let Stated { values, types, shapes: _ } = stated;
        let read = self.at;
        let mut timed = None;
        for (value, ty) in self.m().each(values.into_iter().zip(&types)) {
            match value {
                Some(value) => {
                    self.expr_as(code, cx, value, ty)?;
                    if code.top_timed() {
                        timed = timed.or(Some(value.span));
                    }
                }
                None => code.of(primer_plan::Instr::None, ty),
            }
        }
        self.at = match timed {
            Some(span) => (cx.file, span),
            None => read,
        };
        code.asks_with(source, &types);
        Ok(())
    }

    /// A body as written, or, when writing it stopped, an empty body that
    /// holds the row's place: nothing is loaded once anything is refused.
    ///
    /// What it leaves is held to what the row's body must leave: one value
    /// of the row's type, or nothing for an action, every instruction one
    /// the machine takes ([`typing`]).
    fn finished(&mut self, mut code: Code<'p>, written: Gen, leaves: Leaves<'_>) -> Done<'p> {
        let written = written.and_then(|()| match leaves {
            Leaves::Value(ty) => self.gives(&mut code, Some(0), ty),
            Leaves::Nothing => self.settled(&mut code, Some(0)),
        });
        let done = match written {
            Ok(()) => code.done(),
            Err(Stop) => Code::nothing(),
        };
        self.ops = self.ops.saturating_add(done.len());
        done
    }

    /// Each component other than the root: its props, its own state, its
    /// own actions and its view ([`view`]). Its derives are worked out
    /// where they are read. They are written in the order their files were
    /// handed in ([`crate::checked::SourceFile::handed`]), and in the order
    /// written within a file, except that a component used in a view is
    /// written before the first component whose view uses it, so a region
    /// can name its row ([`Self::used_first`]).
    fn other_components(&mut self, root: &'p ComponentDecl) {
        self.decide_made_and_placed();
        let program = self.program;
        let handed = |component: &ComponentDecl| program.files.get(component.file.0).map_or(usize::MAX, |file| file.handed);
        // Only seed traversal from non-external components (the app's own
        // components, or the library's own components in standalone `[lib]`
        // mode) plus any external component mounted directly by the root's
        // router. External `[lib]` components are emitted only if transitively
        // reachable via `used_first`, keeping unused library components and
        // their assets out of `plan.bin`, `scene.assets`, and Web DOM builds.
        let mut routed: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
        if let Some(router) = &root.router {
            for route in self.m().each(&router.routes) {
                routed.insert(route.component.0);
            }
        }
        let mut order: Vec<usize> = self
            .m()
            .each(0..program.components.len())
            .filter(|&index| {
                routed.contains(&index)
                    || program
                        .components
                        .get(index)
                        .is_some_and(|c| !program.files.get(c.file.0).is_some_and(|f| f.external))
            })
            .collect();
        order.sort_by_key(|index| (program.components.get(*index).map_or(usize::MAX, handed), *index)); // unmetered: as above
        let (order, used) = self.used_first(&order);
        let inherited_needs = self.decide_inherited(&order);
        for index in self.m().each(order) {
            let Some(component) = program.components.get(index) else { continue };
            if component.root || component.is_recording() {
                continue;
            }
            self.emit_component(
                index,
                component,
                used.get(index).copied().unwrap_or(false),
                inherited_needs.get(index).copied().unwrap_or_default(),
            );
        }
    }

    /// Computes which components receive synthetic inherited props across a
    /// `use` or `for` boundary (directly or transitively): `color`,
    /// scheme-dependent `color`, `color-scheme`, combined/forwarded
    /// screen-reader hiding, and forwarded `stack` placement mode. `order`
    /// places callees before callers (`Self::used_first`), so walking it in
    /// reverse propagates top-down in one linear pass.
    fn decide_inherited(&mut self, order: &[usize]) -> Vec<InheritedNeeds> {
        let count = self.program.components.len();
        let mut needs = vec![InheritedNeeds::default(); count]; // unmetered: one per component
        let mut has_top_use = vec![false; count]; // unmetered: one per component
        let mut root_hiding = vec![scene::RootHiding::default(); count]; // unmetered: one per component
        let mut heard_by_comp: Vec<Option<semantics::Heard<'p>>> = Vec::with_capacity(count);
        for (index, component) in self.m().each(self.program.components.iter().enumerate()) {
            if component.root || component.view.is_empty() {
                heard_by_comp.push(None);
            } else {
                if let Some(slot) = has_top_use.get_mut(index) {
                    *slot = scene::has_top_level_use(self.m(), &component.view);
                }
                let heard = semantics::heard(self.m(), self.program, &component.view);
                let hiding = scene::root_hiding_of(self.m(), &component.view, &heard);
                if let Some(slot) = root_hiding.get_mut(index) {
                    *slot = hiding;
                }
                heard_by_comp.push(Some(heard));
            }
        }
        let tokens = &self.program.tokens;
        for &index in self.m().each(order.iter().rev()) {
            let Some(component) = self.program.components.get(index) else { continue };
            if component.root {
                continue;
            }
            let checked = crate::checked::ComponentId(index);
            let caller_heard = heard_by_comp.get(index).and_then(Option::as_ref);
            let start = needs.get(index).copied().unwrap_or_default();
            // `(node, has_color, has_color_dark, has_scheme, local_scheme, in_element, in_stack)`
            let mut stack: Vec<(&ViewNode, bool, bool, bool, bool, bool, bool)> = self
                .m()
                .each(&component.view)
                .map(|node| (node, start.color, start.color_dark, start.scheme, false, false, false))
                .collect();
            while let Some((node, has_color, has_color_dark, has_scheme, local_scheme, in_element, in_stack)) = stack.pop() {
                self.meter.charge(1);
                match node {
                    ViewNode::Element(element) => {
                        let next_local_scheme = local_scheme || element.scheme.is_some();
                        let next_scheme = has_scheme || element.scheme.is_some();
                        let color_attr = self.m().each(&element.attributes).find(|attribute| attribute.name.text == "color");
                        let (next_color, next_color_dark) = match color_attr {
                            Some(attr) => {
                                let uses_dark = color_uses_dark(self.meter, tokens, &attr.value, has_color_dark, next_local_scheme)
                                    || attr.disabled.as_ref().is_some_and(|part| color_uses_dark(self.meter, tokens, part, has_color_dark, next_local_scheme));
                                (true, uses_dark)
                            }
                            None => (has_color, has_color_dark),
                        };
                        let child_in_stack = element.tag.text == "stack";
                        for child in self.m().each(&element.children) {
                            stack.push((child, next_color, next_color_dark, next_scheme, next_local_scheme, true, child_in_stack));
                        }
                    }
                    ViewNode::Use(used) => {
                        if let Some(slot) = needs.get_mut(used.component.0) {
                            if has_color {
                                slot.color = true;
                            }
                            if has_color_dark {
                                slot.color_dark = true;
                            }
                            if has_scheme || used.scheme.is_some() {
                                slot.scheme = true;
                            }
                        }
                        if self.use_placed(checked, used) {
                            let target_top_use = has_top_use.get(used.component.0).copied().unwrap_or(false);
                            let target_hiding = root_hiding.get(used.component.0).copied().unwrap_or_default();
                            let local_hidden = caller_heard
                                .and_then(|heard| heard.hiding_of(self.m(), used))
                                .filter(|hidden| hidden.fixed() != Some(false));
                            let prop_hidden = !in_element && start.hidden;
                            let clash = local_hidden.is_some_and(|site| match site.fixed() {
                                Some(false) => false,
                                Some(true) => target_hiding.dynamic_hidden,
                                None => target_hiding.static_hidden || target_hiding.dynamic_hidden,
                            });
                            if (prop_hidden || (local_hidden.is_some() && (clash || target_top_use)))
                                && let Some(slot) = needs.get_mut(used.component.0)
                            {
                                slot.hidden = true;
                            }
                            let prop_stack = !in_element && start.stack;
                            if (prop_stack || (in_element && in_stack && target_top_use))
                                && let Some(slot) = needs.get_mut(used.component.0)
                            {
                                slot.stack = true;
                            }
                            if self.component_has_flight_keys(used.component)
                                && let Some(slot) = needs.get_mut(used.component.0)
                            {
                                slot.suppress_flight = true;
                            }
                        }
                        if let Some((fill_component, _)) = &used.slot_fill {
                            let (recv_color, recv_color_dark, recv_scheme) = receiver_slot_inherited(
                                self.program,
                                self.meter,
                                tokens,
                                used.component.0,
                                local_scheme || used.scheme.is_some(),
                            );
                            let eff_scheme = recv_scheme || has_scheme || used.scheme.is_some();
                            let slot_color = recv_color || has_color;
                            let slot_color_dark = recv_color_dark || has_color_dark;
                            if let Some(slot) = needs.get_mut(fill_component.0) {
                                if slot_color {
                                    slot.color = true;
                                }
                                if slot_color_dark {
                                    slot.color_dark = true;
                                }
                                if eff_scheme {
                                    slot.scheme = true;
                                }
                            }
                        }
                    }
                    ViewNode::For(rows) => {
                        if let Some(slot) = needs.get_mut(rows.row.component.0) {
                            if has_color {
                                slot.color = true;
                            }
                            if has_color_dark {
                                slot.color_dark = true;
                            }
                            if has_scheme || rows.row.scheme.is_some() {
                                slot.scheme = true;
                            }
                        }
                        if self.use_placed(checked, &rows.row) {
                            let target_top_use = has_top_use.get(rows.row.component.0).copied().unwrap_or(false);
                            let target_hiding = root_hiding.get(rows.row.component.0).copied().unwrap_or_default();
                            let local_hidden = caller_heard
                                .and_then(|heard| heard.hiding_of(self.m(), &rows.row))
                                .filter(|hidden| hidden.fixed() != Some(false));
                            let prop_hidden = !in_element && start.hidden;
                            let clash = local_hidden.is_some_and(|site| match site.fixed() {
                                Some(false) => false,
                                Some(true) => target_hiding.dynamic_hidden,
                                None => target_hiding.static_hidden || target_hiding.dynamic_hidden,
                            });
                            if (prop_hidden || (local_hidden.is_some() && (clash || target_top_use)))
                                && let Some(slot) = needs.get_mut(rows.row.component.0)
                            {
                                slot.hidden = true;
                            }
                            if self.component_has_flight_keys(rows.row.component)
                                && let Some(slot) = needs.get_mut(rows.row.component.0)
                            {
                                slot.suppress_flight = true;
                            }
                        }
                        if let Some((fill_component, _)) = &rows.row.slot_fill {
                            let (recv_color, recv_color_dark, recv_scheme) = receiver_slot_inherited(
                                self.program,
                                self.meter,
                                tokens,
                                rows.row.component.0,
                                local_scheme || rows.row.scheme.is_some(),
                            );
                            let eff_scheme = recv_scheme || has_scheme || rows.row.scheme.is_some();
                            let slot_color = recv_color || has_color;
                            let slot_color_dark = recv_color_dark || has_color_dark;
                            if let Some(slot) = needs.get_mut(fill_component.0) {
                                if slot_color {
                                    slot.color = true;
                                }
                                if slot_color_dark {
                                    slot.color_dark = true;
                                }
                                if eff_scheme {
                                    slot.scheme = true;
                                }
                            }
                        }
                    }
                    ViewNode::If { then, otherwise, .. } => {
                        stack.push((then.as_ref(), has_color, has_color_dark, has_scheme, local_scheme, in_element, in_stack));
                        if let Some(otherwise) = otherwise {
                            stack.push((otherwise.as_ref(), has_color, has_color_dark, has_scheme, local_scheme, in_element, in_stack));
                        }
                    }
                    ViewNode::Match { cases, .. } => {
                        for case in self.m().each(cases) {
                            stack.push((case.shows.as_ref(), has_color, has_color_dark, has_scheme, local_scheme, in_element, in_stack));
                        }
                    }
                    ViewNode::Children { .. } => {}
                }
            }
        }
        needs
    }

    fn emit_component(&mut self, index: usize, component: &'p ComponentDecl, used: bool, needs: InheritedNeeds) {
        let _scope = self.meter.enter_span(component.file.0, component.span);
        self.at = (component.file, component.span);
        self.names(&[component.name.text.as_str()]);
        let id = self.b.component(&component.name.text);
        self.b.canvas(id, look::CANVAS);
        if let Some(slot) = self.components.get_mut(index) {
            *slot = Some(id);
        }
        self.emitted_to_checked.insert(id, crate::checked::ComponentId(index));
        let cx = Cx { at: At::Component(index), component: Some(index), frame: None, params: Vec::new(), held: Vec::new(), file: component.file };
        let mut prop_count = 0usize;
        for prop in self.m().each(&component.props) {
            self.at = (component.file, prop.span);
            match &prop.ty {
                Ty::Action(takes) => {
                    let Ok((names, types)) = self.positional(takes) else { continue };
                    let params: Vec<(&str, primer_plan::TypeId)> = self.m().each(names.iter().zip(types)).map(|(name, ty)| (name.as_str(), ty)).collect();
                    let mut all: Vec<&str> = self.m().each(&params).map(|(name, _)| *name).collect();
                    all.push(prop.name.text.as_str());
                    self.names(&all);
                    self.shape_row_made();
                    self.b.action_prop(id, &prop.name.text, &params);
                    prop_count = prop_count.saturating_add(1);
                }
                ty if crate::check::types::optional_action(ty) => {
                    let message = format!("an action prop is always given an action, never `{}`, so it is never an option", words::NONE);
                    let _ = self.refuse_here(ids::PROP_OPTIONAL_ACTION, message, ids::PROP_OPTIONAL_ACTION.remedy());
                }
                ty => {
                    let Ok(ty) = self.ty(ty) else { continue };
                    self.names(&[prop.name.text.as_str()]);
                    self.b.value_prop(id, &prop.name.text, ty);
                    prop_count = prop_count.saturating_add(1);
                }
            }
        }
        let mut inherited = InheritedProps::default();
        if needs.color {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Optional(Box::new(Ty::Text)))) {
                self.names(&[INHERITED_COLOR_PROP]);
                self.b.value_prop(id, INHERITED_COLOR_PROP, ty);
                inherited.color = Some(position);
                prop_count = prop_count.saturating_add(1);
            }
        }
        if needs.color_dark {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Optional(Box::new(Ty::Text)))) {
                self.names(&[INHERITED_COLOR_DARK_PROP]);
                self.b.value_prop(id, INHERITED_COLOR_DARK_PROP, ty);
                inherited.color_dark = Some(position);
                prop_count = prop_count.saturating_add(1);
            }
        }
        if needs.scheme {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Optional(Box::new(Ty::Boolean)))) {
                self.names(&[INHERITED_DARK_PROP]);
                self.b.value_prop(id, INHERITED_DARK_PROP, ty);
                inherited.dark = Some(position);
                prop_count = prop_count.saturating_add(1);
            }
        }
        if needs.hidden {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Boolean)) {
                self.names(&[INHERITED_HIDDEN_PROP]);
                self.b.value_prop(id, INHERITED_HIDDEN_PROP, ty);
                inherited.hidden = Some(position);
                prop_count = prop_count.saturating_add(1);
            }
        }
        if needs.stack {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Number)) {
                self.names(&[INHERITED_STACK_PROP]);
                self.b.value_prop(id, INHERITED_STACK_PROP, ty);
                inherited.stack = Some(position);
                prop_count = prop_count.saturating_add(1);
            }
        }
        if needs.suppress_flight {
            self.at = (component.file, component.span);
            if let (Some(position), Ok(ty)) = (self.position(prop_count), self.ty(&Ty::Boolean)) {
                self.names(&[INHERITED_SUPPRESS_FLIGHT_PROP]);
                self.b.value_prop(id, INHERITED_SUPPRESS_FLIGHT_PROP, ty);
                inherited.suppress_flight = Some(position);
                let _ = prop_count.saturating_add(1);
            }
        }
        if let Some(slot) = self.inherited_props.get_mut(index) {
            *slot = inherited;
        }
        for state in self.m().each(&component.states) {
            self.at = (component.file, state.span);
            let mut code = Code::new(self.program, self.meter);
            let body = self.expr_as(&mut code, &cx, &state.value, &state.ty);
            let done = self.finished(code, body, Leaves::Value(&state.ty));
            let Ok(ty) = self.ty(&state.ty) else { continue };
            self.names(&[state.name.text.as_str()]);
            let (strings, meter) = (&self.strings, self.meter);
            self.b.own_slot(id, &state.name.text, ty, |e| done.replay(e, strings, meter));
        }
        for action in self.m().each(&component.actions) {
            self.at = (component.file, action.span);
            let mut code = Code::new(self.program, self.meter);
            let mut cx = cx.clone();
            cx.params = self.m().each(&action.receives).map(|field| &field.ty).collect();
            let body = self.steps(&mut code, &cx, &action.steps);
            let done = self.finished(code, body, Leaves::Nothing);
            let Ok(params) = self.field_types(action.receives.iter().map(|field| (field.name.text.as_str(), &field.ty))) else { continue }; // unmetered: `field_types` walks it through the meter
            let mut names: Vec<&str> = vec![action.name.text.as_str()];
            names.extend(self.m().each(&params).map(|(name, _)| *name));
            self.names(&names);
            self.shape_row_made();
            let (strings, meter) = (&self.strings, self.meter);
            self.b.component_action(id, &action.name.text, &params, |e| done.replay(e, strings, meter));
        }
        self.view(component, id, used, &cx);
    }

    /// `order`, the components by position, with each component used in a
    /// view moved before the first that uses it, and the rest as they were:
    /// each is visited in `order`, and written once every component its
    /// view uses is. The checker refuses a component used inside itself
    /// (`view.uses_itself`), so the uses make no loop; one met anyway is
    /// written where it is met. Also whether each component is used in some
    /// view, by position.
    fn used_first(&mut self, order: &[usize]) -> (Vec<usize>, Vec<bool>) {
        let program = self.program;
        let count = program.components.len();
        let mut used = vec![false; count]; // unmetered: one for each component declared
        let mut seen = vec![false; count]; // unmetered: as above
        let mut written = Vec::with_capacity(count);
        // Each component being visited, and the components its view uses
        // still to visit.
        let mut visiting: Vec<(usize, Vec<usize>)> = Vec::new();
        for start in self.m().each(order) {
            if program.components.get(*start).is_some_and(ComponentDecl::is_recording) {
                continue;
            }
            if seen.get(*start).copied().unwrap_or(true) {
                continue;
            }
            if let Some(slot) = seen.get_mut(*start) {
                *slot = true;
            }
            visiting.push((*start, self.uses_of(*start)));
            while let Some((component, uses)) = visiting.last_mut() {
                self.meter.charge(1);
                let component = *component;
                let Some(next) = uses.pop() else {
                    written.push(component);
                    visiting.pop();
                    continue;
                };
                if let Some(slot) = used.get_mut(next) {
                    *slot = true;
                }
                if seen.get(next).copied().unwrap_or(true) {
                    continue;
                }
                if let Some(slot) = seen.get_mut(next) {
                    *slot = true;
                }
                let uses = self.uses_of(next);
                visiting.push((next, uses));
            }
        }
        (written, used)
    }

    /// The components the view of the component at `index` uses, the
    /// first written last, so they are visited in the order written.
    fn uses_of(&self, index: usize) -> Vec<usize> {
        let mut uses = Vec::new();
        if let Some(component) = self.program.components.get(index) {
            view::uses(self.m(), &component.view, &mut uses);
        }
        uses.reverse(); // unmetered: charged as each was found
        uses
    }

    /// A row for each route of the router, with its detents and its swipe.
    /// Each text or icon a `move` row flies with a size of 0 written on it
    /// or given by its style, refused at its 0, or at the `class=` that
    /// gives it (`move.zero_box`): a text or an icon flies scaled, and a
    /// box of no size has nothing to scale ([`moves`]).
    fn moved_boxes(&mut self, _root: &'p ComponentDecl) {
        let program = self.program;
        let found = moves::of(program, self.meter);
        for zero in self.m().each(&found.zero) {
            let Some(component) = program.components.get(zero.component.0) else { continue };
            let what = if zero.size.element.tag.text == words::TEXT { "a text" } else { "an icon" };
            let property = zero.size.attribute.name.text.as_str();
            self.at = (component.file, zero.size.at);
            let written = if matches!(zero.size.shown, crate::checked::Shown::Percent(_)) { "0%" } else { "0" };
            let message = format!("`{}` is {what} that `move` flies, and its `{property}` is {written}, so it has no box to scale", zero.id);
            let _ = self.refuse_here(ids::MOVE_ZERO_BOX, message, ids::MOVE_ZERO_BOX.remedy());
        }
    }

    fn stack_rows(&mut self, root: &'p ComponentDecl) {
        let Some(router) = &root.router else { return };
        for route in self.m().each(&router.routes) {
            self.at = (root.file, route.span);
            let Some(Some(component)) = self.components.get(route.component.0).copied() else {
                let _ = self.fault("a route of the router showing the root");
                continue;
            };
            let presentation = route.presentation.plan();
            let params: Vec<&str> = self.m().each(&route.params).map(String::as_str).collect();
            let mut names = vec![route.name.text.as_str()];
            names.extend(self.m().each(&params).copied());
            self.names(&names);
            self.meter.charge(route.path.len());
            let id = self.b.stack_route(&route.name.text, &route.path, &params, component, presentation);
            self.b.stack_route_surface(id, route.surface.plan());
            // A nested row names the earlier row it is nested under, and
            // for each of that row's parameters the position of its own
            // that fills it, as `open` puts the page beneath.
            if let Some(parent) = route.parent {
                match self.stack_routes.get(parent).copied() {
                    Some(above) => {
                        self.b.stack_route_parent(id, above, &route.parent_fills);
                    }
                    None => {
                        let _ = self.fault("a nested route under one written after it");
                    }
                }
            }
            for detent in self.m().each(&route.detents) {
                let detent = match *detent {
                    crate::checked::Detent::Medium => primer_plan::Detent::Medium,
                    crate::checked::Detent::Large => primer_plan::Detent::Large,
                    crate::checked::Detent::Points(points) => primer_plan::Detent::Points(points),
                    crate::checked::Detent::Percent(percent) => primer_plan::Detent::Percent(percent),
                    crate::checked::Detent::FitContent => primer_plan::Detent::FitContent,
                };
                self.b.detent(id, detent);
            }
            match &route.swipe {
                crate::checked::SwipeDecl::Unsaid => {}
                crate::checked::SwipeDecl::None => {
                    self.b.swipe(id, primer_plan::Swipe::None);
                }
                crate::checked::SwipeDecl::Control { id: control, mode } => {
                    self.names(&[control.as_str()]);
                    self.b.swipe_control_with_mode(id, control, *mode);
                }
            }
            if let Some(presentationend) = route.presentationend
                && let Ok(action) = self.root_action(presentationend)
            {
                self.b.stack_route_presentationend(id, action);
            }
            if let Some(timing) = route.timing {
                self.b.stack_route_timing(id, timing);
            }
            if Some(id) != self.stack_route_of(self.stack_routes.len()) {
                let _ = self.fault("a route of the router written out of its place");
            }
            self.stack_routes.push(id);
        }
        // The row an opened link's address no route matches goes to.
        if let Some(notfound) = router.notfound {
            match self.stack_routes.get(notfound).copied() {
                Some(id) => {
                    self.b.router_notfound(id);
                }
                None => {
                    let _ = self.fault("a `notfound` row with no route row");
                }
            }
        }
        self.swipe_rows(router);
    }

    /// The row of the router's route at `route`. The rows are written after
    /// the components, one for each route in order, so a component's `path`
    /// names a route's row by its place before it is written.
    pub(super) fn stack_route_of(&self, route: usize) -> Option<primer_plan::StackRouteId> {
        if let Some(id) = self.stack_routes.get(route) {
            return Some(*id);
        }
        let routes = self.root().and_then(|root| root.router.as_ref()).map_or(0, |router| router.routes.len());
        if route >= routes {
            return None;
        }
        u32::try_from(route).ok().map(primer_plan::StackRouteId)
    }

    /// The controls a swipe presses: for each component a row of the stack
    /// shows, and each `id` a row names in its swipe, the element of that
    /// `id` in the component's own view, outside any use and any row of a
    /// `for`, when it has a press: its object, the handler its press runs,
    /// each view `if` side above it, outermost first, and its `disabled=`.
    /// An element of the `id` with no press, a use or a `for` of it, or none
    /// at all, makes no row: a swipe there closes the sheet or pops the
    /// page. Each component is looked at once, by its position, and each
    /// `id` is at most a name long, so each lookup is charged its length.
    fn swipe_rows(&mut self, router: &'p crate::checked::RouterDecl) {
        let program = self.program;
        let mut ids: BTreeMap<&'p str, ()> = BTreeMap::new();
        let mut named: Vec<&'p str> = Vec::new();
        let mut shown = vec![false; program.components.len()]; // unmetered: one for each component declared
        let mut components = Vec::new();
        for route in self.m().each(&router.routes) {
            if let crate::checked::SwipeDecl::Control { id, .. } = &route.swipe {
                self.meter.charge(code::find(ids.len(), id.len()));
                if ids.insert(id.as_str(), ()).is_none() {
                    named.push(id.as_str());
                }
            }
            if let Some(seen) = shown.get_mut(route.component.0).filter(|seen| !**seen) {
                *seen = true;
                components.push(route.component);
            }
        }
        for component in self.m().each(components) {
            let (Some(Some(row)), Some(decl)) = (self.components.get(component.0).copied(), program.components.get(component.0)) else {
                continue;
            };
            let unlowered_decl = self.unlowered.components.get(component.0).unwrap_or(decl);
            for id in self.m().each(named.iter().copied()) {
                self.meter.charge(id.len());
                let mut under = Vec::new();
                if let Some(element) = control_in(self.meter, &decl.view, id, &mut under).filter(|element| element.press.is_some()) {
                    self.at = (decl.file, element.span);
                    let Some(object) = self.view_objects.get(&(row, element.span)).copied() else {
                        let _ = self.fault("a swipe's control with no object");
                        continue;
                    };
                    let Some(handler) = self.view_taps.get(&(row, object)).copied() else {
                        let _ = self.fault("a swipe's control with no handler of its press");
                        continue;
                    };
                    let mut sides = Vec::new();
                    for (span, arm) in self.m().each(under) {
                        let Some(region) = self.view_regions.get(&(row, span)).copied() else {
                            let _ = self.fault("a view's `if` or `match` with no region");
                            continue;
                        };
                        sides.push((region, arm));
                    }
                    let disabled = match &element.disabled {
                        Some(Shown::Bound(_)) => primer_plan::PressDisabled::Bound,
                        Some(Shown::Fixed(expr)) if semantics::written(self.meter, expr) == Some(primer_plan::Value::Bool(true)) => primer_plan::PressDisabled::Always,
                        _ => primer_plan::PressDisabled::Never,
                    };
                    self.names(&[id]);
                    self.b.swipe_press(row, id, object, handler, &sides, disabled);
                } else if let Some((slot_comp_idx, slot_under, lowered_el)) = lowered_slot_control(self.program, self.meter, &decl.view, id, &mut under)
                    .filter(|(_, _, element)| element.press.is_some())
                {
                    let mut unlowered_under = Vec::new();
                    let Some(unlowered_el) = slot_control_in(self.meter, &unlowered_decl.view, id, &mut unlowered_under, false)
                        .filter(|element| element.press.is_some())
                    else {
                        continue;
                    };
                    let Some(press) = unlowered_el.press.as_ref() else { continue };
                    let Some(Some(slot_row)) = self.components.get(slot_comp_idx).copied() else {
                        continue;
                    };
                    self.at = (unlowered_decl.file, lowered_el.span);
                    let Some(slot_object) = self.view_objects.get(&(slot_row, lowered_el.span)).copied() else {
                        let _ = self.fault("a slotted swipe's control with no object");
                        continue;
                    };
                    let Some(slot_handler) = self.view_taps.get(&(slot_row, slot_object)).copied() else {
                        let _ = self.fault("a slotted swipe's control with no handler of its press");
                        continue;
                    };
                    let mut slot_sides = Vec::new();
                    for (span, arm) in self.m().each(slot_under) {
                        let Some(region) = self.view_regions.get(&(slot_row, span)).copied() else {
                            let _ = self.fault("a slotted view's `if` or `match` with no region");
                            continue;
                        };
                        slot_sides.push((region, arm));
                    }
                    let slot_disabled = match &lowered_el.disabled {
                        Some(Shown::Bound(_)) => primer_plan::PressDisabled::Bound,
                        Some(Shown::Fixed(expr)) if semantics::written(self.meter, expr) == Some(primer_plan::Value::Bool(true)) => primer_plan::PressDisabled::Always,
                        _ => primer_plan::PressDisabled::Never,
                    };
                    self.names(&[id]);
                    self.b.swipe_press(slot_row, id, slot_object, slot_handler, &slot_sides, slot_disabled);

                    // Emit the page-level forwarding control with the page's own
                    // tap handler (no synthetic `disabled` binding: liveness,
                    // inner `if`/`match` sides, and `disabled` are read from
                    // the live slot-fill instance by `nux-machine::swipe`).
                    let object = self.b.object(row, "");
                    let cx = Cx { at: At::Component(component.0), component: Some(component.0), frame: None, params: Vec::new(), held: Vec::new(), file: unlowered_decl.file };
                    let Some(handler) = self.handler(row, object, unlowered_decl, unlowered_el, press, words::TAP_EVENT, &cx) else {
                        continue;
                    };
                    let mut sides = Vec::new();
                    for (span, arm) in self.m().each(under) {
                        let Some(region) = self.view_regions.get(&(row, span)).copied() else {
                            let _ = self.fault("a view's `if` or `match` with no region");
                            continue;
                        };
                        sides.push((region, arm));
                    }
                    self.names(&[id]);
                    self.b.swipe_press(row, id, object, handler, &sides, primer_plan::PressDisabled::Never);
                }
            }
        }
    }

    /// Each root action, then each action made for a request that runs
    /// later.
    fn action_rows(&mut self, root: &'p ComponentDecl) {
        let cx = self.root_cx(At::Root);
        for action in self.m().each(&root.actions) {
            let _scope = self.meter.enter_span(root.file.0, action.span);
            self.at = (root.file, action.span);
            let mut code = Code::new(self.program, self.meter);
            let mut cx = cx.clone();
            cx.params = self.m().each(&action.receives).map(|field| &field.ty).collect();
            let body = self.steps(&mut code, &cx, &action.steps);
            let done = self.finished(code, body, Leaves::Nothing);
            let params = self.field_types(action.receives.iter().map(|field| (field.name.text.as_str(), &field.ty))).unwrap_or_default(); // unmetered: `field_types` walks it through the meter
            let writes: Vec<SlotId> = self.m().each(&action.writes).filter_map(|state| self.slots.get(*state).copied()).collect();
            let mut names: Vec<&str> = vec![action.name.text.as_str()];
            names.extend(self.m().each(&params).map(|(name, _)| *name));
            self.names(&names);
            self.shape_row_made();
            let client = done.needs_client(self.meter, |ext| self.runs_on_client(ext));
            let (strings, meter) = (&self.strings, self.meter);
            let id = self.b.action(&action.name.text, &params, &writes, |e| done.replay(e, strings, meter));
            let home = match action.home {
                crate::checked::Home::Client => primer_plan::Home::Client,
                crate::checked::Home::Server => primer_plan::Home::Server,
                crate::checked::Home::Either => primer_plan::Home::Either,
            };
            let guessed = if client { primer_plan::Home::Client } else { primer_plan::Home::Either };
            if home != guessed {
                self.b.home(id, home);
                self.homed = self.homed.saturating_add(1);
            }
        }
        for index in self.m().each(0..self.later.len()) {
            let Some(later) = self.later.get(index) else { continue };
            // The name and the types, copied out once for each action made.
            self.meter.charge(later.name.len().saturating_add(later.takes.len()));
            let (name, takes, request) = (later.name.clone(), later.takes.clone(), later.request);
            let mut code = Code::new(self.program, self.meter);
            let mut cx = cx.clone();
            cx.params = takes.clone();
            let body = self.request(&mut code, &cx, request);
            let body = body.and_then(|()| self.settled(&mut code, Some(0)));
            let done = self.finished(code, body, Leaves::Nothing);
            let Ok((value_names, types)) = self.positional(&takes) else { continue };
            let params: Vec<(&str, primer_plan::TypeId)> = self.m().each(value_names.iter().zip(types)).map(|(name, ty)| (name.as_str(), ty)).collect();
            let mut names: Vec<&str> = vec![name.as_str()];
            names.extend(self.m().each(&params).map(|(name, _)| *name));
            self.names(&names);
            self.shape_row_made();
            let (strings, meter) = (&self.strings, self.meter);
            self.b.action(&name, &params, &[], |e| done.replay(e, strings, meter));
        }
    }

    /// What each row of the stack gives each prop of what it shows.
    fn fills(&mut self, root: &'p ComponentDecl) {
        let program = self.program;
        // A row of the stack reads the entry it shows as parameter 0.
        let mut entry_cx = self.root_cx(At::Root);
        entry_cx.params = vec![&Ty::Entry];
        let cx = &entry_cx;
        let stack: Vec<(primer_plan::StackRouteId, crate::checked::ComponentId, &'p Vec<Fill>)> = root
            .router
            .iter() // unmetered: the one router
            .flat_map(|router| router.routes.iter().enumerate()) // unmetered: walked through `each` below
            .filter_map(|(route, row)| Some((*self.stack_routes.get(route)?, row.component, &row.fills)))
            .collect();
        for (id, component, fills) in self.m().each(stack) {
            let props = program.components.get(component.0).map(|component| component.props.as_slice()).unwrap_or(&[]);
            for (position, (fill, prop)) in self.m().each(fills.iter().zip(props).enumerate()) {
                let Ok(position) = u16::try_from(position) else {
                    let message = format!("a component takes at most {} props, and this row gives {}", u32::from(u16::MAX) + 1, fills.len());
                    let _ = self.too_large(ids::LIMIT_PLAN, &message);
                    continue;
                };
                match fill {
                    Fill::Value(value) => {
                        self.at = (root.file, value.span);
                        if matches!(&prop.ty, Ty::Optional(inner) if matches!(**inner, Ty::Action(_))) {
                            // Refused where the prop is declared.
                            continue;
                        }
                        let done = self.prop_value(cx, value, &prop.ty, "its route");
                        let (strings, meter) = (&self.strings, self.meter);
                        self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                    }
                    Fill::Action { span, action, leading } => {
                        self.at = (root.file, *span);
                        let Ty::Action(takes) = &prop.ty else { continue };
                        let takes: Vec<&Ty> = self.m().each(takes).collect();
                        let receives = root.actions.get(*action).map(|action| action.receives.as_slice()).unwrap_or(&[]);
                        let mut values = Vec::new();
                        let mut fixed = true;
                        for (value, receive) in self.m().each(leading.iter().zip(receives)) {
                            self.at = (root.file, value.span);
                            match self.fixed(value, &receive.ty) {
                                Ok(Some(value)) => values.push(value),
                                Ok(None) => {
                                    let message = "what a route row hands an action ahead of the prop's own values is fixed when the program is compiled: write a value, an enum value, or a list or shape of them".to_string();
                                    let _ = self.refuse_here(ids::ROUTE_LEADING_NOT_FIXED, message, ids::ROUTE_LEADING_NOT_FIXED.remedy());
                                    fixed = false;
                                }
                                Err(Stop) => fixed = false,
                            }
                        }
                        self.at = (root.file, *span);
                        let exact = self.takes_exactly(*action, leading.len(), &takes).is_ok();
                        let Ok(action) = self.root_action(*action) else { continue };
                        if fixed && exact {
                            for value in self.m().each(&values) {
                                self.meter.charge(value.size().map_or(usize::MAX, |size| size as usize));
                            }
                            self.b.stack_fill_action(id, position, action, &values);
                        }
                    }
                    Fill::Request { span, request } => {
                        self.at = (root.file, *span);
                        let Ty::Action(takes) = &prop.ty else { continue };
                        let takes: Vec<&Ty> = self.m().each(takes).collect();
                        let Ok(action) = self.later_action(request, &takes) else { continue };
                        self.b.stack_fill_action(id, position, action, &[]);
                    }
                    Fill::Prop { span, .. } => {
                        // The root has no props, so its rows hand none on.
                        self.at = (root.file, *span);
                        let _ = self.fault("a route's row handing on an action prop of the root");
                    }
                }
            }
            if let Some(inherited) = self.inherited_props.get(component.0).copied() {
                let none_fill = |emit: &mut Self, ty: Ty| -> Done<'p> {
                    let mut code = Code::new(emit.program, emit.meter);
                    code.of(primer_plan::Instr::None, &ty);
                    emit.finished(code, Ok(()), Leaves::Value(&ty))
                };
                if let Some(position) = inherited.color {
                    let done = none_fill(self, Ty::Optional(Box::new(Ty::Text)));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
                if let Some(position) = inherited.color_dark {
                    let done = none_fill(self, Ty::Optional(Box::new(Ty::Text)));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
                if let Some(position) = inherited.dark {
                    let done = none_fill(self, Ty::Optional(Box::new(Ty::Boolean)));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
                if let Some(position) = inherited.hidden {
                    let mut code = Code::new(self.program, self.meter);
                    code.i(primer_plan::Instr::Bool(false));
                    let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
                if let Some(position) = inherited.stack {
                    let mut code = Code::new(self.program, self.meter);
                    code.constant(primer_plan::Value::Number(primer_plan::Number::new(0.0).unwrap_or(primer_plan::Number::ZERO)), &Ty::Number);
                    let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Number));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
                if let Some(position) = inherited.suppress_flight {
                    let mut code = Code::new(self.program, self.meter);
                    code.i(primer_plan::Instr::Bool(false));
                    let done = self.finished(code, Ok(()), Leaves::Value(&Ty::Boolean));
                    let (strings, meter) = (&self.strings, self.meter);
                    self.b.stack_fill_value(id, position, |e| done.replay(e, strings, meter));
                }
            }
        }
    }

    /// A value handed to a prop of a component, `value` as `ty`, written
    /// in `cx`: what a route's row gives, or a use in a view. Such a value
    /// is worked out again only at a step that changes what it reads, and
    /// nothing wakes the record for it, so one that reads the clock would
    /// keep the reading of one moment: it is refused `since.shown`, the
    /// refusal saying `by`, what gives it.
    fn prop_value(&mut self, cx: &Cx<'p>, value: &'p crate::checked::Expr, ty: &Ty, by: &str) -> Done<'p> {
        let mut code = Code::new(self.program, self.meter);
        let body = self.expr_as(&mut code, cx, value, ty);
        let body = match body {
            Ok(()) if code.reads_clock() => Err(self.refuse_here(
                ids::SINCE_SHOWN,
                format!("a component is handed what {by} gives as it is shown, and not again as time passes, so a time from `{}` stops counting there", crate::words::SINCE),
                ids::SINCE_SHOWN.remedy(),
            )),
            body => body,
        };
        self.finished(code, body, Leaves::Value(ty))
    }

    /// A row for each task of the root, in the order written: its `when`,
    /// its key, its schedule, its action and its waiting condition. A time of day is the moment
    /// the client works out on the person's clock ([`Emit::next_time`]).
    fn task_rows(&mut self, root: &'p ComponentDecl) {
        let cx = self.root_cx(At::Root);
        for task in self.m().each(&root.tasks) {
            self.at = (root.file, task.span);
            let mut armed = Code::new(self.program, self.meter);
            armed.watch();
            let written = self.expr(&mut armed, &cx, &task.when);
            let armed = self.finished(armed, written, Leaves::Value(&Ty::Boolean));
            let key = match &task.key {
                Some(key) => {
                    let mut code = Code::new(self.program, self.meter);
                    code.watch();
                    let written = self.expr(&mut code, &cx, key);
                    Some(self.finished(code, written, Leaves::Value(&key.ty)))
                }
                None => None,
            };
            // A call part is a level deeper in the waiting condition than
            // in the `when` (`WAITING_LEVEL` says why one is enough).
            let mut code = Code::new(self.program, self.meter);
            code.watch();
            self.waiting_level = crate::limits::WAITING_LEVEL;
            let written = self.expr(&mut code, &cx, &task.waits);
            self.waiting_level = 0;
            let waits = self.finished(code, written, Leaves::Value(&Ty::Boolean));
            // The clock-open condition needs no level: it is never deeper
            // than the `when`.
            let mut code = Code::new(self.program, self.meter);
            code.watch();
            let written = self.expr(&mut code, &cx, &task.open);
            let open = self.finished(code, written, Leaves::Value(&Ty::Boolean));
            let moment = match task.schedule {
                Schedule::AfterNext(time) => {
                    let mut code = Code::new(self.program, self.meter);
                    let written = self.next_time(&mut code, time);
                    Some(self.finished(code, written, Leaves::Value(&Ty::Optional(Box::new(Ty::Moment)))))
                }
                _ => None,
            };
            let Ok(action) = self.root_action(task.action) else { continue };
            let else_action = task.otherwise.and_then(|otherwise| self.root_action(otherwise).ok());
            self.names(&[task.name.text.as_str()]);
            let (strings, meter, b) = (&self.strings, self.meter, &mut self.b);
            let write_moment = |e: &mut Emitter<'_>| {
                if let Some(done) = &moment {
                    done.replay(e, strings, meter);
                }
            };
            let schedule = match task.schedule {
                Schedule::After(length) => TaskSchedule::After(types::millis(&length)),
                Schedule::AfterNext(_) => TaskSchedule::AfterMoment(&write_moment),
                Schedule::Every(length) => TaskSchedule::Every(types::millis(&length)),
                Schedule::Change => TaskSchedule::Change,
            };
            let id = b.task(&task.name.text, |e| armed.replay(e, strings, meter), schedule, action);
            if let Some(key) = &key {
                b.task_key(id, |e| key.replay(e, strings, meter));
            }
            if let Some(within) = task.within {
                b.task_within(id, types::millis(&within));
            }
            if let Some(else_act) = else_action {
                b.task_else(id, else_act);
            }
            self.waiting.push((id, waits, open));
            if task.phone {
                b.task_phone(id);
            }
            if let Some(side) = task.starts {
                self.starting.push((id, side, task.once));
            }
        }
    }

    /// A row for each `on` line of the root, in the order written, the
    /// plan's first entry rows: the event by the name the host sends it
    /// by, started on the side it happens on, how often it may start, and
    /// the action, which takes the first of the event's values.
    fn hearing_rows(&mut self, root: &'p ComponentDecl) {
        for hearing in self.m().each(&root.hearings) {
            self.at = (root.file, hearing.span);
            let Ok(action) = self.root_action(hearing.action) else { continue };
            let else_action = hearing.otherwise.and_then(|otherwise| self.root_action(otherwise).ok());
            let none: [&dyn Fn(&mut Emitter<'_>); 0] = [];
            let id = self.b.entry(action, &none);
            self.names(&[hearing.host.as_str()]);
            let (starts, entry_surface) = match hearing.side {
                Side::Client => (Place::Client, primer_plan::EntrySurface::Client),
                Side::Server => (Place::Server, primer_plan::EntrySurface::Server),
                Side::Web => (Place::Client, primer_plan::EntrySurface::Web),
            };
            self.b.entry_on_event(id, starts, &hearing.host);
            self.b.entry_surface(id, entry_surface);
            if let Some(within) = hearing.within {
                self.b.entry_within(id, types::millis(&within));
            }
            if let Some(else_act) = else_action {
                self.b.entry_else(id, else_act);
            }
            // The router hands an opened link's address to this line.
            if hearing.navigate {
                self.b.router_navigate(id);
            }
            match hearing.limit {
                Frequency::Always => {}
                Frequency::Once => {
                    self.b.entry_frequency(id, primer_plan::Frequency::Once);
                }
                Frequency::Every(length) => {
                    self.b.entry_frequency(id, primer_plan::Frequency::Every(types::millis(&length)));
                }
            }
        }
    }

    /// The rows a task starts an Experience through with none open, after
    /// the `on` lines' rows: for each side that judges a task that does not
    /// start once ever, one `on rest` row of the side's, client first, and then one of its own for
    /// each task that starts once ever, in the order written, which holds
    /// that limit. Each runs an action with nothing in it: what the start
    /// does is the task's, which fires in the step that starts it.
    fn rest_rows(&mut self, _root: &'p ComponentDecl) {
        if self.starting.is_empty() {
            return;
        }
        let starting = std::mem::take(&mut self.starting);
        self.names(&[REST_ACTION]);
        let action = self.b.action(REST_ACTION, &[], &[], |_| {});
        let none: [&dyn Fn(&mut Emitter<'_>); 0] = [];
        let mut shared: [Option<primer_plan::EntryId>; 2] = [None, None];
        for (index, side) in [Side::Client, Side::Server].into_iter().enumerate() { // unmetered: two sides
            if starting.iter().any(|&(_, judged, once)| judged == side && !once) { // unmetered: a task each, charged when its row was made
                let id = self.b.entry(action, &none);
                self.b.entry_on(id, known::place_of(side), On::Rest(None));
                shared[index] = Some(id);
            }
        }
        for &(task, side, once) in self.m().each(&starting) {
            let entry = if once {
                let id = self.b.entry(action, &none);
                self.b.entry_on(id, known::place_of(side), On::Rest(Some(task)));
                self.b.entry_frequency(id, primer_plan::Frequency::Once);
                Some(id)
            } else {
                shared[usize::from(side == Side::Server)]
            };
            if let Some(entry) = entry {
                self.b.task_starts(task, entry);
            }
        }
    }

    /// Each frame value of a `keyframes` block that is not written out,
    /// worked out as the machine works it out when the Experience runs
    /// ([`nux_machine::value_at_start`]), kept for the scene
    /// ([`Self::frame_values`]). Its code is written once, as any value's
    /// is, and replayed as a derive row into a copy of the plan written so
    /// far ([`Self::probe`]), which is let go: the plan written next holds
    /// no row nobody reads. The checker lets it read nothing that changes,
    /// so the machine works it out over nothing.
    ///
    /// A value the machine cannot work out, or a text that is no color, is
    /// refused at the frame (`keyframes.value`). A number is held to what
    /// the scene stores, the largest `f32` either way, as a curve's points
    /// are; past that the property's own conversion holds it, as it holds a
    /// value bound on a tag. A number of a `translate`, a `scale` or a
    /// `rotate` is stored as one written out is
    /// ([`crate::check::stored_move`]): `rotate=(45 + 45)` keys the turn
    /// `rotate=90` does.
    fn frame_values(&mut self, _root: &'p ComponentDecl) {
        let program = self.program;
        let mut shipped_keyframes = vec![false; program.keyframes.len()]; // unmetered: one per block
        let mut recording_keyframes = vec![false; program.keyframes.len()]; // unmetered: one per block
        for component in self.m().each(&program.components) {
            let target = if component.is_recording() { &mut recording_keyframes } else { &mut shipped_keyframes };
            self.mark_component_keyframes(component, target);
        }
        // This emit works out the blocks a shipped component plays. A block
        // nothing plays is worked out in an emit of its own whose plan is
        // let go ([`unplayed_frame_values`]), so it writes no row into the
        // plan that ships; a block only a recording plays is worked out with
        // the recording.
        let include: Vec<bool> = (0..program.keyframes.len())
            .map(|index| {
                let shipped = shipped_keyframes.get(index).copied().unwrap_or(false);
                let recorded = recording_keyframes.get(index).copied().unwrap_or(false);
                if self.unplayed_frames { !shipped && !recorded } else { shipped }
            })
            .collect(); // unmetered: one per block
        self.evaluate_frame_values(&include);
    }

    fn mark_component_keyframes(&self, component: &'p ComponentDecl, target: &mut [bool]) {
        if let Some(rec) = &component.recording
            && let Some(slot) = target.get_mut(rec.keyframes)
        {
            *slot = true;
        }
        if let Some(animator) = &component.animator {
            for layer in self.m().each(&animator.layers) {
                for state in self.m().each(&layer.states) {
                    let anims = state.animations();
                    for anim in self.m().each(&anims) {
                        if let Some(slot) = target.get_mut(anim.keyframes) {
                            *slot = true;
                        }
                    }
                }
            }
        }
        let mut pending: Vec<&'p ViewNode> = self.m().each(&component.view).collect();
        while let Some(node) = pending.pop() { // unmetered: each node charged when pushed
            match node {
                ViewNode::Element(element) => {
                    for animation in self.m().each(element.keying()) {
                        if let Some(slot) = target.get_mut(animation.keyframes) {
                            *slot = true;
                        }
                    }
                    for join in self.m().each(&element.graphics_keys) {
                        if let Some(slot) = target.get_mut(join.animation.keyframes) {
                            *slot = true;
                        }
                    }
                    if let Some(svg) = &element.svg {
                        let mut parts: Vec<&'p ElementDecl> = self.m().each(&svg.parts).collect();
                        while let Some(part) = parts.pop() { // unmetered: each part charged when pushed
                            for animation in self.m().each(part.keying()) {
                                if let Some(slot) = target.get_mut(animation.keyframes) {
                                    *slot = true;
                                }
                            }
                            if let Some(drawn) = &part.part {
                                parts.extend(self.m().each(&drawn.parts));
                            }
                        }
                    }
                    pending.extend(self.m().each(&element.children));
                }
                ViewNode::If { then, otherwise, .. } => {
                    pending.push(then);
                    if let Some(otherwise) = otherwise {
                        pending.push(otherwise);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in self.m().each(cases) {
                        pending.push(&case.shows);
                    }
                }
                ViewNode::Use(used) => {
                    pending.extend(self.m().each(&used.children));
                    for slot_fill in self.m().each(&used.named_slots) {
                        pending.extend(self.m().each(&slot_fill.nodes));
                    }
                }
                ViewNode::For(row) => {
                    if row.inline {
                        pending.extend(self.m().each(&row.body));
                    } else {
                        pending.extend(self.m().each(&row.row.children));
                        for slot_fill in self.m().each(&row.row.named_slots) {
                            pending.extend(self.m().each(&slot_fill.nodes));
                        }
                    }
                }
                ViewNode::Children { fallback, .. } => {
                    pending.extend(self.m().each(fallback));
                }
            }
        }
    }

    fn evaluate_frame_values(&mut self, include: &[bool]) {
        let program = self.program;
        let mut worked: Vec<(usize, FileId, &'p str, &'p Expr, Done<'p>, primer_plan::TypeId)> = Vec::new();
        for (index, block) in self.m().each(program.keyframes.iter().enumerate()) {
            if !include.get(index).copied().unwrap_or(false) {
                continue;
            }
            // Its frames under no heading, then under each heading.
            let headed = block.headings.iter().flat_map(|heading| &heading.frames); // unmetered: each frame charged below
            for frame in self.m().each(block.frames.iter().chain(headed)) {
                for key in self.m().each(&frame.keys) {
                    let crate::checked::KeyValue::Look(crate::checked::Keyed::Worked(expr)) = &key.value else { continue };
                    // A shorthand key expanded onto four corners shares one
                    // source expression; evaluate it once.
                    if self.m().each(&worked).any(|(i, _, _, other, _, _)| *i == index && other.span == expr.span) {
                        continue;
                    }
                    self.at = (block.file, expr.span);
                    let cx = Cx { at: At::Root, component: self.root_index(), frame: None, params: Vec::new(), held: Vec::new(), file: block.file };
                    let mut code = Code::new(program, self.meter);
                    let written = self.expr_as(&mut code, &cx, expr, &expr.ty);
                    let refused = written.is_err();
                    let done = self.finished(code, written, Leaves::Value(&expr.ty));
                    if let (Ok(ty), false) = (self.ty(&expr.ty), refused) {
                        worked.push((index, block.file, key.property.as_str(), expr, done, ty));
                    }
                }
            }
        }
        // Also collect worked expressions in co-authored CSS box frames on
        // `<shader>` / `<model3d>` / `<scene3d>` graphics animations.
        for component in self.m().each(&program.components) {
            let mut pending: Vec<&'p ViewNode> = self.m().each(&component.view).collect();
            while let Some(node) = pending.pop() { // unmetered: each node charged when pushed
                match node {
                    ViewNode::Element(element) => {
                        for join in self.m().each(&element.graphics_keys) {
                            let index = join.animation.keyframes;
                            if !include.get(index).copied().unwrap_or(false) {
                                continue;
                            }
                            let Some(block) = program.keyframes.get(index) else { continue };
                            for frame in self.m().each(&join.box_frames) {
                                for key in self.m().each(&frame.keys) {
                                    let crate::checked::KeyValue::Look(crate::checked::Keyed::Worked(expr)) = &key.value else { continue };
                                    if self.m().each(&worked).any(|(i, _, _, other, _, _)| *i == index && other.span == expr.span) {
                                        continue;
                                    }
                                    self.at = (block.file, expr.span);
                                    let cx = Cx { at: At::Root, component: self.root_index(), frame: None, params: Vec::new(), held: Vec::new(), file: block.file };
                                    let mut code = Code::new(program, self.meter);
                                    let written = self.expr_as(&mut code, &cx, expr, &expr.ty);
                                    let refused = written.is_err();
                                    let done = self.finished(code, written, Leaves::Value(&expr.ty));
                                    if let (Ok(ty), false) = (self.ty(&expr.ty), refused) {
                                        worked.push((index, block.file, key.property.as_str(), expr, done, ty));
                                    }
                                }
                            }
                            for frame in self.m().each(&join.frames) {
                                for key in self.m().each(&frame.keys) {
                                    let crate::checked::GraphicsKeyValue::Color(crate::checked::Keyed::Worked(expr)) = &key.value else { continue };
                                    if self.m().each(&worked).any(|(i, _, _, other, _, _)| *i == index && other.span == expr.span) {
                                        continue;
                                    }
                                    self.at = (block.file, expr.span);
                                    let cx = Cx { at: At::Root, component: self.root_index(), frame: None, params: Vec::new(), held: Vec::new(), file: block.file };
                                    let mut code = Code::new(program, self.meter);
                                    let written = self.expr_as(&mut code, &cx, expr, &expr.ty);
                                    let refused = written.is_err();
                                    let done = self.finished(code, written, Leaves::Value(&expr.ty));
                                    if let (Ok(ty), false) = (self.ty(&expr.ty), refused) {
                                        worked.push((index, block.file, words::COLOR_PROPERTY, expr, done, ty));
                                    }
                                }
                            }
                        }
                        pending.extend(self.m().each(&element.children));
                    }
                    ViewNode::If { then, otherwise, .. } => {
                        pending.push(then);
                        if let Some(otherwise) = otherwise {
                            pending.push(otherwise);
                        }
                    }
                    ViewNode::Match { cases, .. } => {
                        for case in self.m().each(cases) {
                            pending.push(&case.shows);
                        }
                    }
                    ViewNode::Use(used) => {
                        pending.extend(self.m().each(&used.children));
                    }
                    ViewNode::For(row) => {
                        if row.inline {
                            pending.extend(self.m().each(&row.body));
                        } else {
                            pending.extend(self.m().each(&row.row.children));
                        }
                    }
                    ViewNode::Children { .. } => {}
                }
            }
        }
        // A program already refused holds a body in place of each value
        // refused, which no copy loads: it is refused for that, and its
        // frames are not worked out.
        if worked.is_empty() || self.meter.out() || self.stopped() {
            return;
        }
        let (router, meter) = (self.router_slot.is_some(), self.meter);
        let probed = self.probe(true, |b, strings| {
            // The location type, as the plan written next names it.
            if router {
                b.location_type();
            }
            meter.each(worked.iter()).map(|(_, _, _, _, done, ty)| b.derive(FRAME_VALUE, *ty, |e| done.replay(e, strings, meter))).collect::<Vec<DeriveId>>()
        });
        let (plan, rows) = match probed {
            Ok(probed) => probed,
            // The copy is the plan written so far and a row for each value:
            // past one of a plan's limits, the program is too large, as the
            // plan written next is refused when it is ([`Self::load_refused`]).
            Err(LoadError::Malformed(malformed)) if past(malformed.problem).is_some() => {
                let root = self.root().map_or((FileId(0), Span::new(Pos::new(1, 1), Pos::new(1, 1))), |root| (root.file, root.span));
                self.at = root;
                let limits = primer_plan::PlanLimits::for_budget(self.program.budget);
                let message = too_large(&malformed, past(malformed.problem).unwrap_or_default(), limits, None, None);
                let _ = self.refuse_here(ids::LIMIT_PLAN, message, ids::LIMIT_PLAN.remedy());
                return;
            }
            Err(error) => {
                let _ = self.fault(&format!("the plan its frame values are worked out over does not load: {error:?}"));
                return;
            }
        };
        for ((index, file, property, expr, _, _), row) in self.m().each(worked.iter().zip(rows)) {
            self.at = (*file, expr.span);
            let Some(body) = plan.tables().derives.get(usize::try_from(row.0).unwrap_or(usize::MAX)).map(|derive| derive.body) else {
                let _ = self.fault("a frame value's row the copy does not hold");
                continue;
            };
            let value = match nux_machine::value_at_start(&plan, body) {
                Ok(primer_plan::Value::Number(number)) => match crate::words::takes(property).and_then(|takes| crate::check::stored_move(takes, &[number.get()])) {
                    Some(crate::check::StoredMove::Pair(text)) => Some(primer_plan::Value::text(text)),
                    Some(crate::check::StoredMove::Turn(radians)) => primer_plan::Value::number(radians),
                    None => {
                        let most = f64::from(f32::MAX);
                        primer_plan::Value::number(number.get().clamp(-most, most))
                    }
                },
                Ok(value @ primer_plan::Value::Text(_)) => {
                    let aims = look::property(property).map_or(&[][..], |property| property.aims);
                    if self.meter.each(aims).any(|aim| aim.kind.written(&value).is_none()) {
                        let primer_plan::Value::Text(text) = &value else { continue };
                        let kind = if *property == words::BOX_SHADOW {
                            "shadow"
                        } else if *property == words::FILTER || *property == words::BACKDROP_FILTER {
                            "filter"
                        } else {
                            "color"
                        };
                        let message = format!("this value of `{property}` is worked out as `{text}`, which is not a {kind}");
                        self.meter.charge(message.len());
                        let _ = self.refuse_here(ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                        continue;
                    }
                    Some(value)
                }
                Ok(_) => None,
                Err(trip) => {
                    let message = format!("this value of `{property}` cannot be worked out when the file compiles: {}", trip.kind.sentence());
                    self.meter.charge(message.len());
                    let _ = self.refuse_here(ids::KEYFRAMES_VALUE, message, ids::KEYFRAMES_VALUE.remedy());
                    continue;
                }
            };
            match value {
                Some(value) => {
                    self.frame_values.insert((*index, expr.span), value);
                }
                None => {
                    let _ = self.fault("a frame value the machine works out as neither a number nor a text");
                }
            }
        }
    }

    // ---- The end ---------------------------------------------------------------

    /// The tables, loaded, or the refusals.
    fn finish(&mut self) -> Result<Plan, Refused> {
        let _phase = self.meter.enter_phase(WorkPhase::EmitFinish);
        // What the builder reads as it finishes: each action whose home was
        // set for each action and each op of every body.
        let root = self.root();
        let actions = root.map_or(0, |root| root.actions.len()).saturating_add(self.later.len());
        self.meter.charge(actions.saturating_mul(self.homed).saturating_add(self.ops));
        if self.meter.out() {
            return Err(self.out_of_work());
        }
        if self.stopped() {
            return Err(self.refusals_found());
        }
        // When `scene()` did not run yet, build the scene descriptions now so
        // `made_rows`, `assets`, and `transitions` fill the plan's tables
        // before `builder.finish()` and `load_plan`.
        if !self.viewed.is_empty() {
            self.populate_made();
            if self.meter.out() {
                return Err(self.out_of_work());
            }
            if self.stopped() {
                return Err(self.refusals_found());
            }
        }
        if self.b.kind() == primer_plan::PlanKind::Experience {
            let hearings = self.program.hearings();
            self.meter.charge(hearings.len());
            self.b.set_hearings(hearings);
        }
        // A program with a `routes` table names its location type on the
        // router's row, whatever reads one, so a location may be a prop or a
        // parameter in any such program. Made after every other type, so the
        // rest of the plan is as it was.
        if self.router_slot.is_some() {
            self.b.location_type();
        }
        // Each task's waiting condition, the last bodies written: none for
        // a task the machine finds standing.
        let waiting = std::mem::take(&mut self.waiting);
        let standing = self.standing(&waiting);
        let (strings, meter) = (&self.strings, self.meter);
        for ((id, waits, _), standing) in meter.each(waiting.iter().zip(standing)) {
            if !standing {
                self.b.task_waits(*id, |e| waits.replay(e, strings, meter));
            }
        }
        if self.b.kind() == primer_plan::PlanKind::Experience
            && let Some(goal) = &self.program.goal
        {
            self.b.goal(&goal.event, goal.within_ms);
        }
        let builder = core::mem::replace(&mut self.b, Builder::new("", "", 0));
        let mut tables: Tables = builder.finish();
        self.mark_holders(&mut tables);
        self.populate_entry_wait_reads(&mut tables);
        // What a task's condition reads is saved as she goes, beside
        // what the author marked `persist`: at most each
        // task's bodies, each exit's and each derive's walked once, and
        // each slot.
        let walked = |code| tables.body(code).map_or(0, <[primer_plan::Instr]>::len);
        let tasks = self.m().each(tables.tasks.iter()).fold(0, |sum: usize, task| {
            let moment = match task.schedule {
                primer_plan::Schedule::AfterMoment(code) => walked(code),
                _ => 0,
            };
            sum.saturating_add(walked(task.when)).saturating_add(task.key.map_or(0, walked)).saturating_add(moment)
        });
        let exits = self.m().each(tables.exits.iter()).fold(0, |sum: usize, exit| sum.saturating_add(walked(exit.condition)));
        let derives = self.m().each(tables.derives.iter()).fold(0, |sum: usize, derive| sum.saturating_add(walked(derive.body)));
        self.meter.charge(tasks.saturating_add(exits).saturating_add(derives).saturating_add(tables.slots.len()));
        primer_plan::save_what_conditions_read(&mut tables);
        self.refuse_unsaved_expected(&tables);
        self.refuse_unsaved_reads(&tables);
        if self.meter.out() {
            return Err(self.out_of_work());
        }
        if self.stopped() {
            return Err(self.refusals_found());
        }
        // Loaded as a phone or the server loads it, with the machine's own
        // check (`load_plan`: the tables, then admission), so a plan the
        // compiler writes is one every host opens. This is the one check:
        // the compiler keeps no copy of admission's rules.
        let provides = self.provides(&tables);
        let limits = primer_plan::PlanLimits::for_budget(self.program.budget);
        let table_summary = PlanTableSummary::from_tables(&tables, self.meter);
        if self.meter.out() {
            return Err(self.out_of_work());
        }
        nux_machine::load_plan_with_limits(tables, &provides, limits)
            .map_err(|error| self.load_refused(&error, Some(&table_summary)))
    }

    /// What the host provides the plan of `tables`: each send performed,
    /// and for a server program what the server provides.
    fn provides(&self, tables: &Tables) -> Provides {
        let provides = Provides::nothing().performing(self.performed.clone());
        // A server program is loaded as the server loads it.
        if tables.header.kind == primer_plan::PlanKind::Server { provides.on_server() } else { provides }
    }

    /// Whether each task of `waiting` is standing: the condition the
    /// checker writes for judging it (`TaskDecl::open`) is true at the
    /// start, as the machine judges it ([`nux_machine::true_at_start`]).
    /// The judgment needs a loaded plan, so it is made over a copy of the
    /// rows written so far with each task's judged condition in its row;
    /// that copy is let go, and the
    /// plan written next holds each waiting condition instead. A plan that
    /// does not load, and a run that trips, leaves each task waiting: the
    /// plan written next says why if it is the plan's fault.
    fn standing(&self, waiting: &[(TaskId, Done<'p>, Done<'p>)]) -> Vec<bool> {
        if waiting.is_empty() {
            return Vec::new();
        }
        let meter = self.meter;
        let probed = self.probe(false, |b, strings| {
            for (id, _, open) in meter.each(waiting.iter()) {
                b.task_waits(*id, |e| open.replay(e, strings, meter));
            }
        });
        let Ok((plan, ())) = probed else {
            return vec![false; waiting.len()]; // unmetered: one flag a task, each task's row charged as it was written
        };
        let t = plan.tables();
        self.meter
            .each(waiting.iter())
            .map(|(id, _, _)| {
                t.tasks.get(usize::try_from(id.0).unwrap_or(usize::MAX)).and_then(|task| task.waits).is_some_and(|open| nux_machine::true_at_start(&plan, open))
            })
            .collect()
    }

    /// A copy of the rows written so far, with what `write` adds to it,
    /// finished and loaded, and what `write` gave, for the machine to judge
    /// what is written when the file compiles: whether a task is standing
    /// ([`Self::standing`]) and each frame value ([`Self::frame_values`]).
    /// The copy is let go, so the plan written next is as it was. One copy
    /// a plan, uncharged: every part of it was charged as written.
    fn probe<T>(&self, strip_views: bool, write: impl FnOnce(&mut Builder, &RefCell<Strings>) -> T) -> Result<(Plan, T), LoadError> {
        let mut probe = self.b.clone();
        let strings = RefCell::new(self.strings.borrow().clone());
        let made = write(&mut probe, &strings);
        let mut tables = probe.finish();
        if strip_views && tables.elements.is_empty() {
            // Frame-value evaluation runs during `program_rows()` before
            // `scene()`/`populate_made()` emits `tables.elements`. Strip
            // component view rows from this throwaway probe copy so
            // `check_placed` does not reject placed `ArmRoute::Created`
            // regions/bindings whose made elements are written later.
            tables.bindings.clear();
            tables.binding_targets.clear();
            tables.site_constants.clear();
            tables.site_targets.clear();
            tables.regions.clear();
            tables.arms.clear();
            tables.object_arms.clear();
            tables.arm_props.clear();
            tables.handed.clear();
            tables.inputs.clear();
            tables.engine_events.clear();
            tables.event_arguments.clear();
            tables.swipe_controls.clear();
            tables.swipe_sides.clear();
            tables.islands.clear();
            tables.handlers.clear();
            tables.arguments.clear();
            tables.shared_elements.clear();
            for component in self.m().each(&mut tables.components) {
                component.bindings = primer_plan::Rows::new(0, 0);
                component.regions = primer_plan::Rows::new(0, 0);
                component.inputs = primer_plan::Rows::new(0, 0);
                component.engine_events = primer_plan::Rows::new(0, 0);
            }
        }
        self.mark_holders(&mut tables);
        primer_plan::save_what_conditions_read(&mut tables);
        let provides = self.provides(&tables);
        Plan::load_for_budget(tables, &provides, self.program.budget).map(|plan| (plan, made))
    }

    /// The one refusal of a program whose plan needed more work than its
    /// size gives it.
    fn out_of_work(&self) -> Refused {
        out_of_work(self.program, self.meter)
    }

    /// The refusals and faults found, what is listed and what is counted
    /// decided as the checker's are ([`shown`]). The emitter offers no
    /// edit, so no file's text is given to judge one.
    fn refusals_found(&mut self) -> Refused {
        let program = self.program;
        let found = core::mem::take(&mut self.refusals);
        let faults = core::mem::take(&mut self.faults);
        shown(found, faults, |file| program.files.get(file).map_or("", |file| file.path.as_str()), |_| None, Stage::Writing)
    }

    /// What `load_plan` (the loader, then admission) refused in a plan the
    /// emitter wrote: past one of the
    /// plan's limits, the program is too large; anything else is a fault
    /// of the emitter's, as the checker and the emitter between them see
    /// to everything the loader holds a plan to.
    fn load_refused(&self, error: &LoadError, summary: Option<&PlanTableSummary>) -> Refused {
        let program = self.program;
        let root = self.root();
        let root_file = root.map_or(FileId(0), |root| root.file);
        let path = program.files.get(root_file.0).map_or("", |file| file.path.as_str());
        let place = root.map(|root| Spot { file: path.to_string(), at: root.span });
        match error {
            LoadError::Malformed(malformed) if malformed.table == Table::Derives && malformed.problem == Problem::StartTrips => {
                match self.derive_declared(malformed.row) {
                    Some(declared) => self.derive_cannot_start(&declared),
                    None => self.past_a_limit(malformed, path, root.map(|root| root.span), "cannot start, as written, when the Experience starts", summary),
                }
            }
            LoadError::Malformed(malformed) => {
                let what = format!(
                    "the plan's {:?} row {} `{}` {}",
                    malformed.table,
                    malformed.row,
                    malformed.field,
                    malformed.problem.describe()
                );
                match past(malformed.problem) {
                    Some(past) => self.past_a_limit(malformed, path, root.map(|root| root.span), past, summary),
                    _ => ids::fault_alone(format!("the plan written for this program does not load: {what}"), place, Stage::Writing),
                }
            }
            LoadError::Needs(needs) => ids::fault_alone(format!("the plan written for this program needs {needs:?}"), place, Stage::Writing),
        }
    }

    /// Maps a plan `(table, row)` back to a user declaration `(file, span, label)` when possible.
    fn row_attribution(&self, table: Table, row: u32) -> Option<(FileId, Span, String)> {
        let idx = usize::try_from(row).ok()?;
        match table {
            Table::Components => {
                let comp_idx = self.components.iter().position(|made| *made == Some(ComponentId(row)))?; // unmetered: cold error attribution over emitted components
                let comp = self.program.components.get(comp_idx)?;
                Some((comp.file, comp.name.span, format!("component `{}`", comp.name.text)))
            }
            Table::Actions => {
                let root = self.root()?;
                let action = root.actions.get(idx)?;
                Some((root.file, action.name.span, format!("action `{}`", action.name.text)))
            }
            Table::Derives => {
                let decl = self.derive_declared(row)?;
                let kind = if decl.outside { "top-level derive" } else { "derive" };
                Some((decl.file, decl.name.span, format!("{kind} `{}`", decl.name.text)))
            }
            Table::Reads => {
                let root = self.root()?;
                let read_idx = self.reads.iter().position(|made| *made == Some(primer_plan::ReadId(row)))?; // unmetered: cold error attribution over root reads
                let read = root.reads.get(read_idx)?;
                Some((root.file, read.name.span, format!("resource `{}`", read.name.text)))
            }
            Table::Mutations => {
                let root = self.root()?;
                let mut_idx = self.mutations.iter().position(|made| *made == primer_plan::MutationId(row))?; // unmetered: cold error attribution over root mutations
                let decl = root.mutations.get(mut_idx)?;
                Some((root.file, decl.name.span, format!("mutation `{}`", decl.name.text)))
            }
            Table::Slots => {
                let root = self.root()?;
                let slot_idx = self.slots.iter().position(|made| *made == SlotId(row))?; // unmetered: cold error attribution over root slots
                let state = root.states.get(slot_idx)?;
                Some((root.file, state.name.span, format!("state `{}`", state.name.text)))
            }
            Table::Tasks => {
                let root = self.root()?;
                let task = root.tasks.get(idx)?;
                Some((root.file, task.name.span, format!("task `{}`", task.name.text)))
            }
            _ => None,
        }
    }

    /// A plan past one of its limits in `malformed`'s table, refused at the
    /// attributed declaration (or root when unmapped) as a program too large.
    fn past_a_limit(
        &self,
        malformed: &primer_plan::Malformed,
        default_path: &str,
        root: Option<Span>,
        past: &str,
        summary: Option<&PlanTableSummary>,
    ) -> Refused {
        let attribution = self.row_attribution(malformed.table, malformed.row);
        let (path, at, who) = match attribution {
            Some((file, span, label)) => {
                let attributed_path = self.program.files.get(file.0).map_or(default_path, |f| f.path.as_str());
                (attributed_path, span, Some(label))
            }
            None => (default_path, root.unwrap_or(Span::new(Pos::new(1, 1), Pos::new(1, 1))), None),
        };
        let limits = primer_plan::PlanLimits::for_budget(self.program.budget);
        let message = too_large(malformed, past, limits, summary, who.as_deref());
        ids::alone(ids::LIMIT_PLAN, path, at, message, ids::LIMIT_PLAN.remedy(), Stage::Writing)
    }

    /// The `derive` the plan's derive row `row` was written for: one of the
    /// root's, or one outside any component. None for a row no `derive`
    /// declares.
    fn derive_declared(&self, row: u32) -> Option<DeriveDeclared<'p>> {
        let program = self.program;
        let id = DeriveId(row);
        if let Some(index) = self.m().each(self.derives.iter()).position(|made| *made == Some(id)) {
            let root = self.root()?;
            let derive = root.derives.get(index)?;
            return Some(DeriveDeclared { file: root.file, name: &derive.name, outside: false });
        }
        let index = self.m().each(self.facts.iter()).position(|made| matches!(made, FactRow::Made(made) if *made == id))?;
        let fact = program.facts.get(index)?;
        Some(DeriveDeclared { file: fact.file, name: &fact.name, outside: true })
    }

    /// A `derive` that cannot be worked out over a new record, refused at
    /// its name. The machine does not say which of its limits the start
    /// passed, so the message names the most common: a text grown past the
    /// largest value, its size worked out by the plan's one size rule.
    fn derive_cannot_start(&self, declared: &DeriveDeclared<'_>) -> Refused {
        let path = self.program.files.get(declared.file.0).map_or("", |file| file.path.as_str());
        let name = declared.name.text.as_str();
        let most = primer_plan::limits::MAX_VALUE_SIZE.saturating_sub(primer_plan::Measure::text(0).size);
        let message = format!(
            "`{name}` cannot be worked out when the Experience starts: working it out from the values the Experience starts with passes one of the machine's limits. The most common cause is a value that grows too large ({} bytes of text at most)",
            grouped(most)
        );
        let fix = if declared.outside {
            Remedy::written_ways(
                Written::FactCannotStart,
                format!(
                    "Make `{name}` smaller at the start: build it from fewer or shorter values, or keep it in a state of the component instead, one that starts small and grows when the Experience needs it."
                ),
                2,
            )
        } else {
            Remedy::written_ways(
                Written::DeriveCannotStart,
                format!(
                    "Make `{name}` smaller at the start: build it from fewer or shorter values, or keep it in a state that starts small and grows when the Experience needs it."
                ),
                2,
            )
        };
        ids::alone(ids::LIMIT_PLAN, path, declared.name.span, message, fix, Stage::Writing)
    }
}

/// A `derive` as it was declared, for a refusal at it
/// ([`Emit::derive_declared`]).
struct DeriveDeclared<'p> {
    file: FileId,
    name: &'p crate::syntax::Name,
    /// Whether it is declared outside any component.
    outside: bool,
}

/// `n` written with a comma between each group of three digits.
fn grouped(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() { // unmetered: the digits of one number
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What a plan the loader refuses for `problem` is past, when that is one
/// of the plan's limits: the program is too large. None for any other
/// problem, a fault of the emitter's.
fn past(problem: Problem) -> Option<&'static str> {
    match problem {
        Problem::TooLarge => Some("are past a fixed limit"),
        Problem::StackTooDeep => Some("hold too many values at once"),
        Problem::TooDeep => Some("nest too deeply"),
        Problem::TooMuchWork => Some("take more work to check than the program's size allows"),
        Problem::StartTrips => Some("cannot start, as written, when the Experience starts"),
        _ => None,
    }
}

#[derive(Default)]
struct ComponentTableCounts {
    props: u32,
    slots: u32,
    actions: u32,
    bindings: u32,
    regions: u32,
    inputs: u32,
    engine_events: u32,
}

#[derive(Default)]
struct PlanTableSummary {
    components: Vec<ComponentTableCounts>,
    reads: u32,
    prepared: u32,
    mutations: u32,
    tasks: u32,
    stack_route_params: Vec<u32>,
    stack_route_detents: Vec<u32>,
    region_arms: Vec<u32>,
    handler_args: Vec<u32>,
    engine_event_args: Vec<u32>,
}

impl PlanTableSummary {
    fn from_tables(tables: &Tables, meter: &Meter) -> Self {
        let components = meter
            .each(&tables.components)
            .map(|c| ComponentTableCounts {
                props: c.props.len,
                slots: c.slots.len,
                actions: c.actions.len,
                bindings: c.bindings.len,
                regions: c.regions.len,
                inputs: c.inputs.len,
                engine_events: c.engine_events.len,
            })
            .collect();
        let stack_route_params = meter.each(&tables.stack_routes).map(|r| r.params.len).collect();
        let stack_route_detents = meter.each(&tables.stack_routes).map(|r| r.detents.len).collect();
        let region_arms = meter.each(&tables.regions).map(|r| r.arms.len).collect();
        let handler_args = meter.each(&tables.handlers).map(|h| h.arguments.len).collect();
        let engine_event_args = meter.each(&tables.engine_events).map(|e| e.arguments.len).collect();
        Self {
            components,
            reads: u32::try_from(tables.reads.len()).unwrap_or(u32::MAX),
            prepared: u32::try_from(tables.prepared.len()).unwrap_or(u32::MAX),
            mutations: u32::try_from(tables.mutations.len()).unwrap_or(u32::MAX),
            tasks: u32::try_from(tables.tasks.len()).unwrap_or(u32::MAX),
            stack_route_params,
            stack_route_detents,
            region_arms,
            handler_args,
            engine_event_args,
        }
    }
}

/// Concrete `(observed, limit)` counts for a loader limit failure when known.
fn plan_limit_numbers(
    malformed: &primer_plan::Malformed,
    limits: primer_plan::PlanLimits,
    summary: Option<&PlanTableSummary>,
) -> (Option<u32>, Option<u32>) {
    let row = usize::try_from(malformed.row).ok();
    match (malformed.table, malformed.field, malformed.problem) {
        (Table::Components, "props", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.props)),
            Some(limits.max_props),
        ),
        (Table::Components, "slots", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.slots)),
            Some(limits.max_component_slots),
        ),
        (Table::Components, "actions", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.actions)),
            Some(limits.max_component_actions),
        ),
        (Table::Components, "bindings", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.bindings)),
            Some(limits.max_bindings),
        ),
        (Table::Components, "regions", Problem::TooLarge) => {
            let observed_regions = summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.regions));
            if observed_regions.is_some_and(|n| n > limits.max_regions) {
                (observed_regions, Some(limits.max_regions))
            } else {
                (None, Some(limits.max_instances))
            }
        }
        (Table::Components, "regions", Problem::TooDeep) => (None, Some(limits.max_view_depth)),
        (Table::Components, "inputs", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.inputs)),
            Some(limits.max_inputs),
        ),
        (Table::Components, "engine_events", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.components.get(r)).map(|c| c.engine_events)),
            Some(limits.max_engine_events),
        ),
        (Table::Reads, "size", Problem::TooLarge) => (summary.map(|s| s.reads), Some(limits.max_reads)),
        (Table::Prepared, "size", Problem::TooLarge) => (summary.map(|s| s.prepared), Some(limits.max_reads)),
        (Table::Mutations, "size", Problem::TooLarge) => (summary.map(|s| s.mutations), Some(primer_plan::limits::MAX_MUTATIONS)),
        (Table::Tasks, "size", Problem::TooLarge) => (summary.map(|s| s.tasks), Some(primer_plan::limits::MAX_TASKS)),
        (Table::StackRoutes, "params", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.stack_route_params.get(r)).copied()),
            Some(primer_plan::limits::MAX_ROUTE_PARAMS),
        ),
        (Table::StackRoutes, "detents", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.stack_route_detents.get(r)).copied()),
            Some(primer_plan::limits::MAX_DETENTS),
        ),
        (Table::Regions, _, Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.region_arms.get(r)).copied()),
            Some(primer_plan::limits::MAX_ARMS),
        ),
        (Table::Handlers, "arguments", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.handler_args.get(r)).copied()),
            Some(primer_plan::limits::MAX_ARGUMENTS),
        ),
        (Table::EngineEvents, "arguments", Problem::TooLarge) => (
            summary.and_then(|s| row.and_then(|r| s.engine_event_args.get(r)).copied()),
            Some(primer_plan::limits::MAX_ARGUMENTS),
        ),
        (Table::Data, "value", Problem::TooLarge) => (None, Some(limits.max_value_size)),
        (_, "locals", Problem::TooLarge) => (None, Some(u32::from(primer_plan::limits::MAX_LOCALS))),
        (_, _, Problem::StackTooDeep) => (None, u32::try_from(primer_plan::limits::MAX_STACK).ok()),
        (_, _, Problem::TooDeep) => (None, Some(primer_plan::limits::MAX_NESTING)),
        (_, "admission", Problem::TooMuchWork) => (None, Some(primer_plan::limits::MAX_ADMISSION_WORK)),
        (_, "size", Problem::TooLarge) => (None, Some(limits.max_plan_size)),
        _ => (None, None),
    }
}

/// `limit.plan`'s message for a plan past one of its limits in
/// `malformed`'s table, enriched with field, concrete limit, observed count,
/// and source attribution when available.
fn too_large(
    malformed: &primer_plan::Malformed,
    past: &str,
    limits: primer_plan::PlanLimits,
    summary: Option<&PlanTableSummary>,
    who: Option<&str>,
) -> String {
    let (observed, bound) = plan_limit_numbers(malformed, limits, summary);
    let mut details: Vec<String> = Vec::new();
    details.push(format!("{:?} row {} field `{}`", malformed.table, malformed.row, malformed.field));
    if let Some(who) = who {
        details.push(format!("in {who}"));
    }
    match (observed, bound) {
        (Some(obs), Some(limit)) => details.push(format!("observed {obs}, limit {limit}")),
        (None, Some(limit)) => details.push(format!("limit {limit}")),
        (Some(obs), None) => details.push(format!("observed {obs}")),
        (None, None) => {}
    }
    format!(
        "this program is larger than one program may be: {} {past} ({})",
        table_words(malformed.table),
        details.join("; ") // unmetered: at most 3 diagnostic fragments
    )
}

/// What the author wrote that becomes the rows of `table`, in the words
/// of a program.
fn table_words(table: Table) -> &'static str {
    match table {
        Table::Header => "its parts as a whole",
        Table::Types => "its types",
        Table::Fields => "the fields of its shapes, sends and actions",
        Table::Rules => "the rules of its shapes' fields",
        Table::EnumValues => "its enum values",
        Table::Variants => "the cases of its enums",
        Table::VariantFields => "the fields of its enum cases",
        Table::Features => "the features it uses",
        Table::Slots => "its states and props",
        Table::Derives => "its derives",
        Table::Actions => "its actions",
        Table::Writes => "the states its actions write",
        Table::Components => "its components",
        Table::Props => "its props",
        Table::ComponentSlots => "its components' states",
        Table::ComponentActions => "its components' actions",
        Table::Bindings | Table::BindingTargets | Table::SiteTargets | Table::Faces | Table::FaceSlots => "the values its views read",
        Table::Regions
        | Table::Arms
        | Table::ObjectArms
        | Table::Elements
        | Table::ElementObjects
        | Table::Constants
        | Table::SiteConstants
        | Table::ExitAnimations
        | Table::ExitObjects
        | Table::ExitConstants
        | Table::ExitTargets => "its views' `if`s and lists",
        Table::Follows | Table::FollowParts | Table::FollowConstants | Table::FollowTargets => "its followed animations",
        Table::Motions | Table::MotionParts | Table::MotionConstants | Table::MotionTargets | Table::MotionInputs | Table::MotionTriggers => "its animations",
        Table::ArmProps | Table::Handed => "what its views hand components",
        Table::Inputs => "its views' inputs",
        Table::EngineEvents | Table::EventArguments => "its events",
        Table::Routes => "its routes",
        Table::RouteProps => "what its route rows give",
        Table::Router => "its router",
        Table::StackRoutes => "its stack's routes",
        Table::PathParams => "its routes' parameters",
        Table::Detents => "its sheets' detents",
        Table::StackProps => "what its stack's routes give",
        Table::SwipeControls | Table::SwipeSides => "the controls its swipes press",
        Table::Islands => "the fields a phone draws as its own",
        Table::Anchors => "its overlay anchors",
        Table::Overlays => "its anchored overlays",
        Table::Handlers => "what its views run when pressed",
        Table::Arguments => "what it hands its actions",
        Table::Entries | Table::EntryWaitReads => "its entries",
        Table::Exits => "its exits",
        Table::Goal => "its goal",
        Table::Externs => "its sends",
        Table::Mutations => "its mutations",
        Table::Refreshes => "the reads its mutations refresh",
        Table::Reads => "its resources asked of a source",
        Table::Prepared => "its reads to prepare",
        Table::Resources => "its resources",
        Table::Facts => "what it asks a host",
        Table::Tasks => "its tasks",
        Table::Strings => "its text",
        Table::Code => "its actions, derives and functions",
        Table::Data => "its values",
        Table::Hearings => "its heard events",
        Table::Assets => "its drawn assets",
        Table::Transitions => "its component transitions",
        Table::SharedElements => "its shared elements",
    }
}

/// Every part of a checked program, and where the emitter writes it or
/// why it writes nothing for it. Each declaration is taken apart with no
/// `..`, so a part added to [`Checked`] does not compile until it is
/// listed here, and the emitter written for it or the reason given.
const _: fn(&Checked) = covered;

fn covered(program: &Checked) {
    let Checked {
        files: _,      // only refusals name files
        root: _,       // the record: `root_values`, `action_rows`, `stack_rows`, `fills`, `task_rows`, `hearing_rows`
        enums: _,      // a type the first time one is read (`types::enum_type`), printed as written (`show`), and its first value a place's empty value (`types::empty_value`)
        sets: _,       // the checker's own: the plan holds no type for a set
        shapes: _,     // a type the first time one is read (`types::shape_type`)
        tagged_enums: _, // a type the first time one is read (`types::tagged_enum_type`)
        resources: _,  // a row of what the host answers, the first time one is read (`known::host`)
        externs: _,    // `extern_for`, a row for each tuple of shapes its calls state
        sends: _,      // `extern_for`, a row for each tuple of shapes its calls state
        functions: _,  // a body worked out where it is called
        facts: _,      // a derive row the first time the root's code reads one (`fact_row`), else worked out where it is read
        fact_order: _, // each row is made after every fact it reads, as it is first read
        components,
        needs_server: _, // `program_rows`, into the header
        budget: _,       // selects `PlanLimits::for_budget(budget)` in `Emit::finish` and probes
        bytes: _,        // the budget (`emit_with_work`)
        tokens: _,       // a token's light color, where a look is written out (`look::written_out`)
        keyframes: _,    // the scene's timelines of each element that plays one (`scene::motion`)
        haptics: _,      // resolved at compile time into actions, tests, and keyframes; carried for editor map (`Map::haptics`)
        steps: _,        // the server program (`steps::server`), never the Experience plan
        call_tests: _,   // the server program's tests (`steps::call_tests`)
        matched: _,      // what a view's case name reads, worked out at the start of each body that reads it (`Emit::hoisted`)
        matched_extract: _, // tagged-enum extraction metadata for hoisted view case binders (`Emit::hoist`)
        media_steps: _,  // returned on `ForHost` for `primer-folder` and the authority
        media_step_places: _, // source spans for `warnings::media_unused_resource`
        used_media_steps: _, // used publish-time media steps for `warnings::media_unused_resource`
        media_summary: _, // returned on `ForHost` for `nux check`
        media_only_steps: _, // omitted from the server program (`steps::server`)
        runtime_folder_pictures: _, // listed in `scene.assets` by `emit/scene.rs` when `has_runtime_picture`
        runtime_folder_videos: _, // listed in `scene.assets` by `emit/scene.rs` when `has_runtime_video`
        action_audio_assets: _, // listed in `scene.assets` by `emit/scene.rs` when `include_page`
        runtime_video_poster_steps: _, // listed in `scene.assets` by `emit/scene.rs` when `has_runtime_picture`
        previews: _,     // never emitted to the plan; evaluated for the editor map (`preview_values`)
        people: _,       // never emitted to the plan; carried for the editor map (`Map::people`)
        goal: _,         // emitted to the plan's goal slot (`Builder::goal`)
        assets: _,       // preserved for incremental editor lowering (`Lowering::new_element`)
        drawings: _,     // preserved for incremental editor lowering (`Lowering::new_element`)
        probe_styles: _, // preserved for incremental editor lowering (`Lowering::probe_preamble`)
        file_styles: _,  // preserved for incremental editor lowering (`Lowering::probe_preamble`)
        theme_visible_files: _, // preserved for incremental editor lowering (`Lowering::probe_preamble`)
        token_scopes: _,        // preserved for incremental editor lowering (`Lowering::probe_preamble`)
        fonts: _,               // preserved for combined-typography face recomputation in `emit/slots.rs`
        symbols: _,             // optional symbol/reference index for `nux callers` and `nux rename`, never emitted to plan
        targets: _,      // deployment targets used by target-compatibility warnings (`warnings::target_web_only`)
        required_capabilities: _, // statically derived capability IDs carried to `primer-folder` & bundle manifests
        used_library_widgets: _,  // statically derived external-library host widget tags carried to `primer-folder` & bundle manifests
        compiled_operations: _,   // compiled bounded operations carried to `primer-folder` & `operations.json`
        operation_unused_needs: _, // surfaced by compiler warning `operation.unused_need`
        server_read_advisories: _, // non-blocking structured advisory carried on `ForHost` / `Built` (not emitted to plan)
        redundant_somes: _,        // compiler-checked spans for `unwrap-some-v1` codemod (not emitted to plan)
    } = program;
    for component in components { // unmetered: a check the compiler makes, never run
        let ComponentDecl {
            file: _,
            span: _,
            name: _, // `other_components`; the root is the record
            root: _,
            explicitly_exported: _, // exempts explicitly exported components from `warnings::unused_component`
            transferable: _, // the pairs a `move` row carries (`moves::carry`)
            slot: _,         // checked when a use passes children (`check::view`)
            slots: _,        // declared default and named slots + fallback metadata (`check::view`, `emit::slots`)
            uses_has_slot: _, // triggers call-site specialization (`emit::slots`)
            slot_fill: _,    // lowered synthetic slot component (`emit::slots`)
            slot_uses: _,    // specialized receiver slot-use spans (`emit::slots`, `emit::test`)
            props,
            states,
            derives,
            value_order: _, // `root_values`
            actions,
            router,
            hearings,
            tasks,
            view,
            tests,
            mutations: _, // `root_values`
            reads: _,     // `root_values`, `read_bodies`
            animator: _,  // `Emit::animator`: its inputs and the events its states fire; `scene::motion`: its layers
            host_tags: _, // emitted beside the plan (`recording::emit_recordings`)
            recording: _, // omitted from the shipped plan; emitted beside it (`recording::emit_recordings`)
        } = component;
        if let Some(crate::checked::RouterDecl { span: _, name: _, state: _, routes, notfound: _ }) = router { // `root_values`, the router's slot; `stack_rows`, the `notfound` row
            for crate::checked::StackRouteDecl { span: _, name: _, path: _, params: _, component: _, presentation: _, presentation_at: _, detents: _, swipe: _, presentationend: _, timing: _, fills: _, surface: _, parent: _, parent_fills: _ } in routes {} // unmetered: as above; `stack_rows`, `fills`, the parent and its fills in `stack_rows`
        }
        for FieldDecl { span: _, name: _, ty: _, label: _, rules: _ } in props {} // unmetered: as above; `other_components`, and a prop carries no rule
        for StateDecl { span: _, name: _, ty: _, value: _, persist: _ } in states {} // unmetered: as above; slots and own slots, a root slot marked saved
        for DeriveDecl { span: _, name: _, ty: _, value: _, server: _ } in derives {} // unmetered: as above; root derive rows, else worked out in place
        for ActionDecl { span: _, name: _, receives: _, steps: _, writes: _, home: _, needs: _ } in actions {} // unmetered: as above; `action_rows`, `other_components`, test `provide` metadata
        for crate::checked::HearingDecl { span: _, event: _, host: _, side: _, values: _, limit: _, action: _, navigate: _, within: _, otherwise: _, needs: _ } in hearings {} // unmetered: as above; `hearing_rows`, the host's name, the side, the limit, the action, the router's `navigate` entry, optional `within`/`else` owed delivery, and test `provide` metadata; the values are the action's to take
        for TaskDecl { span: _, name: _, when: _, key: _, schedule: _, action: _, only_here: _, phone: _, starts: _, once: _, waits: _, open: _, within: _, otherwise: _, needs_server: _, needs: _ } in tasks {} // unmetered: as above; `task_rows`, the mark from `phone`, the waiting condition from `waits` and `open`, `within`/`else`, `rest_rows` from `starts` and `once`; `only_here`, `needs_server`, and `needs` are checker/test-side
        covered_view(view);
        covered_tests(tests);
    }
}

/// [`covered`], for the root's tests: not the plan's, but written beside
/// it, each step by [`test`] for `compile_with_tests`.
fn covered_tests(tests: &[TestDecl]) {
    for TestDecl { file: _, span: _, name: _, take: _, steps, devices: _, unnamed: _, settings: _, duration_ms: _ } in tests { // unmetered: a check the compiler makes, never run
        for TestStepDecl { span: _, does, timing: _ } in steps { // unmetered: as above
            match does {
                TestDoes::Given { read: _, key: _, value: _ } // a row found by what is asked (`known::answered`), a constant
                | TestDoes::Provide(_) // capabilities provided to the test runner (`test::act`)
                | TestDoes::ClockTo(_) // a moment on the test's clock (`test::clock_to`)
                | TestDoes::ClockBy(_)
                | TestDoes::Heard { host: _, side: _, fields: _ } // the hearing's row, by name, and constants
                | TestDoes::Wait(_) // pauses the take's clock (`test::act`)
                | TestDoes::Tap(_) // the component rows, objects and regions (`test::element`)
                | TestDoes::TapTwice(_)
                | TestDoes::Press(_)
            | TestDoes::PressKey(_)
            | TestDoes::Focus(_)
            | TestDoes::Blur(_)
            | TestDoes::ExpectFocused(_)
                | TestDoes::Type(_, Typed::Text(_) | Typed::Enter) // as a tap, and the text it types
                | TestDoes::Slide(_, _)
                | TestDoes::Select(_, _)
                | TestDoes::ExpectText { element: _, words: _ }
                | TestDoes::ExpectHas(_)
                | TestDoes::ExpectMissing(_)
                | TestDoes::AppCloses
                | TestDoes::AppOpens
                | TestDoes::Offline
                | TestDoes::Online
                | TestDoes::Size { width: _, height: _ } // numbers the runner tells, as `settings` are
                | TestDoes::Scheme { dark: _ }
                | TestDoes::Motion { reduce: _ }
                | TestDoes::TextSize(_)
                | TestDoes::On(_) // a device's number
                | TestDoes::Answers { ext: _, ty: _, parts: _ } // the send's row, constants
                | TestDoes::AnswersWritten { ext: _, value: _ } // the send's row, constants
                | TestDoes::Fails { ext: _, code: _, reason: _, message: _ } // the send's row, a code and two texts
                | TestDoes::ExpectEntry(_) // the router's route row, by name
                | TestDoes::Swipe // the plan's swipe controls
                | TestDoes::SwipeBack // the same
                | TestDoes::SwipeElement { element: _, direction: _, share: _ }
                | TestDoes::Flick { element: _, direction: _ }
                | TestDoes::Scroll { element: _, x: _, y: _ }
                | TestDoes::ScrollTo { element: _, target: _ }
                | TestDoes::Drag { element: _, x: _, y: _ }
                | TestDoes::PullSheet { x: _, y: _ }
                | TestDoes::Back
                | TestDoes::Navigate { address: _, refused: _ } // the router's rows, read by the machine
                | TestDoes::ExpectOwed(_) // the action's row
                | TestDoes::ExpectHeld(_)
                | TestDoes::ExpectEnded
                | TestDoes::ExpectState { read: _, equal: _, value: _ } // the root's slot, derive row, mutation row or read row, a constant
                | TestDoes::ExpectStateIs { read: _, of: _, variant: _ }
                | TestDoes::ExpectSaved { state: _, name: _, at: _, equal: _, value: _ } // the root's slot, a constant
                | TestDoes::ExpectSavedIs { state: _, name: _, at: _, of: _, variant: _ }
                | TestDoes::ExpectAsked { mutation: _, name: _, failed: _, not: _ } // the root's mutation row
                | TestDoes::ExpectRead { read: _, name: _, is: _, not: _ } // the root's read row
                | TestDoes::ExpectSent { send: _, fields: _ } // the send's row, made by a line of the program (`test::sent_row`), constants
                | TestDoes::ExpectNotSent(_)
                | TestDoes::ExpectCalled { ext: _, fields: _ } // the extern's row, made by a line of the program (`test::called_row`), constants or a host's row
                | TestDoes::ExpectNotCalled(_)
                | TestDoes::ExpectHaptic { preset: _, intensity: _ }
                | TestDoes::ExpectNotHaptic(_)
                | TestDoes::ExpectStatusBar(_)
                | TestDoes::ExpectHomeBar(_) => {}
            }
        }
    }
}

/// [`covered`], for a view: every part of it is written by [`view`].
fn covered_view(nodes: &[ViewNode]) {
    for node in nodes { // unmetered: a check the compiler makes, never run
        covered_node(node);
    }
}

fn covered_node(node: &ViewNode) {
    match node {
        ViewNode::Element(element) => covered_element(element),
        ViewNode::Use(UseDecl {
            span: _,
            name: _,       // where a refusal of it is written
            component: _,  // the arm's component (`view::filled`) and the host's artboard (`scene::drawn_use`)
            id: _,         // the host's name (`scene::drawn_use`), and the object's when it has one (`view::used`)
            shared_element: _, // dynamic or static shared-element flight key (`view::used`, `scene::drawn_use`)
            fills: _,      // the arm's fills (`view::filled`)
            attributes: _, // the host's item record (`scene::drawn_use`), or a binding of the use's object (`view::placement_binding`)
            scheme: _,     // inherited `color-scheme` passed to the child (`view::inherited_dark_fill`)
            server: _,     // the checker's: a value body is written the same wherever it is worked out, as a derive's
            children: _,         // lowered into `slot_fill` (`emit::slots`)
            named_slots: _,      // lowered into specialized receiver (`emit::slots`)
            overrides: _,        // lowered into specialized receiver (`emit::slots`)
            slot_fill: _,        // emitted via `b.arm_slot` (`view::emit_slot_fill`)
            slot_target: _,      // specialized receiver's default target fill (`emit::slots`, `emit::test`)
            named_slot_targets: _, // specialized receiver's named target fills (`emit::slots`, `emit::test`)
            placement_carrier: _, // synthetic `children` placement carrier transparent to `stack` flow (`emit::slots`, `emit::mod`, `emit::scene`, `emit::view`)
        }) => {}
        ViewNode::For(crate::checked::ForDecl {
            span: _,  // where a refusal of it is written (`view::for_region`)
            name: _,  // the item's, read as parameter 0
            index: _, // the index's, read as parameter 1
            list: _,  // the region's subject (`view::listed`), and its bound (`view::fixed_rows`)
            item: _,  // the region's item type, and the type of parameter 0 (`view::for_region`)
            key: _,   // the region's key (`view::for_region`)
            row: _,   // the region's arm (`view::filled`), and the list's row artboard (`scene::drawn_for`)
            body: _,  // inline `for` body lowered into a synthetic row component (`emit::slots`)
            inline: _, // true before `emit::slots` lowers `body` into `row`
        }) => {}
        ViewNode::If { span: _, keep: _, condition: _, written: _, then, otherwise } => { // the condition's words, a test's (`test::element`)
            // A region (`view::choice`), each side an object.
            covered_node(then);
            if let Some(otherwise) = otherwise {
                covered_node(otherwise);
            }
        }
        ViewNode::Match { span: _, chosen: _, arm: _, cases } => { // the value's or the conditions' words, a test's (`test::element`); the region's subject (`view::choice`)
            // A region (`view::choice`), each case an arm.
            for case in cases { // unmetered: one for each case, which the checker charged
                let crate::checked::ShownCase { span: _, written: _, shows } = case; // the pattern's or the condition's words, a test's (`test::element`)
                covered_node(shows);
            }
        }
        ViewNode::Children { span: _, slot: _, fallback } => {
            covered_view(fallback);
        }
    }
}

fn covered_element(element: &ElementDecl) {
    let ElementDecl {
        span: _,
        tag: _, // the Rive file's: the plan names no tag
        id: _,  // the object's name
        shared_element: _, // dynamic or static shared-element flight key
        content,
        attributes,
        class: _,    // where a refusal of what the style gives points (`view::row_flex`, `view::scroll_refusals`)
        disabled: _, // the press's own action reads it (`view::guarded`), and each look while disabled (`look::attribute`)
        press,
        swiperight,
        swipeleft,
        swipeup,
        swipedown,
        swipe_mode: _,
        swipe_threshold: _,
        drag_cross_axis: _,
        scroll_axis: _,
        scroll,
        input,
        toggle,
        slider,
        select,
        option,
        progress,
        appearance: _,
        scheme: _,  // the colors in it and in what it holds (`look::inks`)
        status_bar: _, // emitted as `ComponentRow.system_bars` and optional root binding (`view::emit_system_bars`)
        home_bar: _,   // emitted as `ComponentRow.system_bars` and optional root binding (`view::emit_system_bars`)
        picture: _,             // the scene's own records, an image under its box and the file's asset (`scene::Scene::assets`)
        picture_placeholder: _, // explicit empty placeholder `image ""`: LayoutComponent box with neutral placeholder fill when unstyled
        picture_choices: _,     // multi-choice publish-time media pictures, one `ImageBase` per choice bound on `display`
        runtime_picture: _, // runtime `image <string>` bound under `words::IMAGE_ASSET_KEY` to `Image.assetId` (`ValueKind::ImageAsset`)
        video: _,   // the scene's own records, a video under its box and the file's video and poster assets (`scene::Scene::assets`)
        canvas: _,  // the scene's own records, a ScriptedDrawable + ScriptInput* children under its box and the file's script and shader assets (`scene::Scene::assets`)
        shader: _,  // the scene's own records, a ShaderDrawable + ShaderInput* children under its box and the file's shader asset (`scene::Scene::assets`)
        shader_effects: _, // the scene's own records, ShaderEffect + ShaderInput* children under the element's box (`scene::Scene::assets`)
        shader_paint: _,   // the scene's own records, a ShaderPaint + ShaderInput* children under the element's box (`scene::Scene::assets`)
        model3d: _,        // the scene's own records, a Model3d under its box and the file's Model3d asset (`scene::Scene::assets`)
        scene3d: _,        // the scene's own records, a Scene3d + Scene3dEventSlot + ScriptInput* children under its box (`scene::Scene::assets`)
        symbol: _,  // the scene's own records, its shapes under its box (`scene::Emit::symbol_records`)
        svg: _,     // the scene's own records, a node for each part under its box (`scene::Emit::svg_records`)
        face: _,    // the font asset its text style names (`scene::Scene::assets`)
        face_from: _, // where the face is written, for the editor's map
        raw_border_widths: _, // pre-fold border widths preserved for instance overrides (`emit/slots.rs`)
        run_inherited: _, // paragraph-inherited property names on runs for instance overrides (`emit/slots.rs`)
        run_own_attributes: _, // pre-fill partial run class attributes for instance overrides (`emit/slots.rs`)
        animation: _,       // the scene's own timelines and its layer of the machine (`scene::motion`)
        enter_animation: _, // one-shot enter animation played on mount (`scene::motion`)
        exit_animation: _,  // the exit definition carried on the plan (`scene::motion`)
        joins: _,           // its tracks on the timelines of the animations it joins (`scene::motion`)
        exit_joins: _,      // its tracks on the exit definitions it joins (`scene::motion`)
        graphics_keys: _,   // graphics property/input tracks and co-authored box tracks (`scene::motion`)
        animationend,
        animationcue,
        transitionend,
        scroll_timeline: _, // resolved onto each followed animation and linked to this scroll's constraint (`scene::Emit::follow_records`)
        drag_timeline: _,   // resolved onto each followed animation and linked to this element's drag source (`scene::Emit::follow_records`)
        anchor: _,          // emitted as an `AnchorRow` (`view::view`)
        overlay: _,         // emitted as an `OverlayRow` + `PROP_OVERLAY_*` (`view::view`, `scene::Emit::element`)
        focus: _,           // emitted as `FOCUS_KEY` binding targeting `PROP_CONTROL_FOCUS`
        blur: _,            // emitted as `BLUR_EVENT` handler (`view::view`)
        part: _, // the scene's own records, a node for the part (`scene::Emit::part_records`), its object (`view::element`) and its timelines (`scene::motion::parts_animated`)
        roles: _,   // the record under its box (`semantics::ElementDecl::record_roles`), its `role=` attribute bound
        run: _,     // drawn as a run of its paragraph's one text (`scene::Emit::drawn_run`)
        children,
        tags: _, // the scene's own records, each tag's object under the element's (`scene::Emit::tag_records`), its settings written out
        app: _,  // app-profile (`profile = "app"`) metadata lowered in `emit/view.rs` and `emit/scene.rs`
    } = element;
    // Each is written by the records or bound (`view::look_binding`), as
    // `look::attribute` and `look::content` decide.
    let shown = |shown: &Shown| {
        let (Shown::Bound(_)
        | Shown::Fixed(_)
        | Shown::Percent(_)
        | Shown::Color(_)
        // Its records are the scene's own (`scene::Emit::gradient`), their
        // stops' colors bound as a color is.
        | Shown::Gradient(_)
        | Shown::Shadow(_)
        | Shown::InsetShadow(_)
        | Shown::Filter(_)
        | Shown::BackdropFilter(_)
        | Shown::Keyword(_)
        | Shown::Token(_)
        | Shown::Length(_)
        // Never held past the checker, which places each side of a
        // `padding` or `margin` on its own longhand; one would be a fault
        // (`view::look_at`).
        | Shown::Sides(_)
        | Shown::Apart(_)
        | Shown::Chosen { .. }
        // Records of its own beside each target it eases
        // (`scene::Emit::transitions`).
        | Shown::Transition(_)
        | Shown::Unset) = shown;
    };
    if let Some(Content::Fixed(_) | Content::Bound(_)) = content {}
    // A value while disabled is the machine's, in one value with the
    // attribute's own (`look::attribute`).
    for AttributeDecl { span: _, name: _, value, from: _, disabled, lines: _ } in attributes { // unmetered: as above
        shown(value);
        if let Some(disabled) = disabled {
            shown(disabled);
        }
    }
    // A handler (`view::handler`).
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = press {}
    // Swipe gesture handlers (`view::handler`) and their `DragSource` record (`scene::Emit::element`).
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = swiperight {}
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = swipeleft {}
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = swipeup {}
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = swipedown {}
    // An engine event row (`view::handler`), and the event its layer
    // fires at its end (`scene::motion`).
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = animationend {}
    // An engine event row (`view::handler`), and the event its timeline's
    // callback key fires at its block's cue (`scene::motion`).
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = animationcue {}
    if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = transitionend {}
    // A field (`scene::input_field`): its value and placeholder bound
    // (`view::worked`), its edits and Return handlers (`view::handler`),
    // its most UTF-16 code units in its record.
    if let Some(InputDecl { value, change, submit, placeholder, maxlength: _, kind: _, autofocus: _, autocomplete: _, return_key: _, appearance: _ }) = input {
        let (Content::Fixed(_) | Content::Bound(_)) = value;
        for press in [change, submit].into_iter().flatten() { // unmetered: two
            let (Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = press;
        }
        if let Some(Content::Fixed(_) | Content::Bound(_)) = placeholder {}
    }
    if let Some(crate::checked::ToggleDecl { checked, change, appearance: _ }) = toggle {
        let (Content::Fixed(_) | Content::Bound(_)) = checked;
        if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = change {}
    }
    if let Some(crate::checked::SliderDecl { value, min, max, step, change, appearance: _ }) = slider {
        let (Content::Fixed(_) | Content::Bound(_)) = value;
        let (Content::Fixed(_) | Content::Bound(_)) = min;
        let (Content::Fixed(_) | Content::Bound(_)) = max;
        if let Some(Content::Fixed(_) | Content::Bound(_)) = step {}
        if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = change {}
    }
    if let Some(crate::checked::SelectDecl { value, placeholder, change, appearance: _ }) = select {
        let (Content::Fixed(_) | Content::Bound(_)) = value;
        if let Some(Content::Fixed(_) | Content::Bound(_)) = placeholder {}
        if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = change {}
    }
    if let Some(crate::checked::OptionDecl { value, label }) = option {
        let (Content::Fixed(_) | Content::Bound(_)) = value;
        let (Content::Fixed(_) | Content::Bound(_)) = label;
    }
    if let Some(crate::checked::ScrollControlDecl { snap: _, snap_align: _, index, change, scroll_to }) = scroll {
        if let Some(Content::Fixed(_) | Content::Bound(_)) = index {}
        if let Some(Content::Fixed(_) | Content::Bound(_)) = scroll_to {}
        if let Some(Press::Action { span: _, action: _, arguments: _ } | Press::Prop { span: _, prop: _, arguments: _ }) = change {}
    }
    if let Some(crate::checked::ProgressDecl { value, max }) = progress {
        let (Content::Fixed(_) | Content::Bound(_)) = value;
        let (Content::Fixed(_) | Content::Bound(_)) = max;
    }
    covered_view(children);
}

/// Whether a checked program uses any haptic feature: an imperative
/// `haptic` action statement, a `keyframes` `haptic` track, a read of
/// `device.supportsHaptics`, or a Luau `context:haptic(...)` / `scene:haptic(...)`
/// call inside `<canvas>` or `<scene3d>`.
pub fn checked_uses_haptics(program: &Checked) -> bool {
    let meter = Meter::new(meter::budget(program.bytes));
    if meter.each(&program.keyframes).any(crate::checked::KeyframesDecl::has_haptics) {
        return true;
    }
    if device_supports_haptics_analysis(program, &meter).1 {
        return true;
    }
    for component in meter.each(&program.components) {
        for action in meter.each(&component.actions) {
            if steps_contain_haptic(&action.steps, &meter) {
                return true;
            }
        }
        if view_uses_luau_haptics(&component.view, &meter) {
            return true;
        }
    }
    false
}

fn view_uses_luau_haptics(nodes: &[ViewNode], meter: &Meter) -> bool {
    let mut node_stack: Vec<&ViewNode> = Vec::new();
    let mut elem_stack: Vec<&crate::checked::ElementDecl> = Vec::new();
    for node in meter.each(nodes) {
        node_stack.push(node);
    }
    loop {
        meter.charge(1);
        if let Some(el) = elem_stack.pop() {
            if el.canvas.as_ref().is_some_and(|c| c.has_haptics)
                || el.scene3d.as_ref().is_some_and(|s| s.has_haptics)
            {
                return true;
            }
            if let Some(svg) = &el.svg {
                for svg_part in meter.each(&svg.parts) {
                    elem_stack.push(svg_part);
                }
            }
            if let Some(part) = &el.part {
                for sub_part in meter.each(&part.parts) {
                    elem_stack.push(sub_part);
                }
            }
            for child in meter.each(&el.children) {
                node_stack.push(child);
            }
            continue;
        }
        let Some(node) = node_stack.pop() else {
            break;
        };
        match node {
            ViewNode::Element(el) => elem_stack.push(el),
            ViewNode::Use(used) => {
                for child in meter.each(&used.children) {
                    node_stack.push(child);
                }
                for slot_fill in meter.each(&used.named_slots) {
                    for child in meter.each(&slot_fill.nodes) {
                        node_stack.push(child);
                    }
                }
            }
            ViewNode::For(loop_node) => {
                for child in meter.each(&loop_node.row.children) {
                    node_stack.push(child);
                }
                for slot_fill in meter.each(&loop_node.row.named_slots) {
                    for child in meter.each(&slot_fill.nodes) {
                        node_stack.push(child);
                    }
                }
                for child in meter.each(&loop_node.body) {
                    node_stack.push(child);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                node_stack.push(then);
                if let Some(otherwise) = otherwise {
                    node_stack.push(otherwise);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in meter.each(cases) {
                    node_stack.push(&case.shows);
                }
            }
            ViewNode::Children { fallback, .. } => {
                for child in meter.each(fallback) {
                    node_stack.push(child);
                }
            }
        }
    }
    false
}

fn steps_contain_haptic(steps: &[Step], meter: &Meter) -> bool {
    let mut stack: Vec<&[Step]> = vec![steps];
    while let Some(slice) = stack.pop() {
        meter.charge(1);
        for step in meter.each(slice) {
            match step {
                Step::Haptic { .. } => return true,
                Step::If { then, otherwise, .. } => {
                    stack.push(then);
                    if let Some(otherwise) = otherwise {
                        stack.push(otherwise);
                    }
                }
                Step::Match { cases, .. } => {
                    for case in meter.each(cases) {
                        stack.push(&case.steps);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn ty_mentions_shape(ty: &Ty, target: ShapeId, meter: &Meter) -> bool {
    let mut stack = vec![ty];
    while let Some(cur) = stack.pop() {
        meter.charge(1);
        match cur {
            Ty::Shape(shape) if *shape == target => return true,
            Ty::List(inner) | Ty::Optional(inner) => stack.push(inner),
            Ty::Map { value, .. } => stack.push(value),
            _ => {}
        }
    }
    false
}

fn expr_uses_device_supports_haptics(root: &Expr, device_shape: ShapeId, meter: &Meter) -> bool {
    let mut stack = vec![root];
    while let Some(expr) = stack.pop() {
        meter.charge(1);
        match &expr.kind {
            crate::checked::ExprKind::Field { field: crate::checked::Field::Shape { shape, index }, .. }
                if *shape == device_shape && *index == 3 =>
            {
                return true;
            }
            crate::checked::ExprKind::Call(crate::checked::Call::Shape { shape, .. }) if *shape == device_shape => {
                return true;
            }
            _ => {}
        }
        expr.each_part(&mut |part| stack.push(part));
    }
    false
}

fn steps_use_device_supports_haptics(steps: &[Step], device_shape: ShapeId, meter: &Meter) -> bool {
    let mut stack: Vec<&[Step]> = vec![steps];
    while let Some(slice) = stack.pop() {
        meter.charge(1);
        for step in meter.each(slice) {
            match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => {
                    if expr_uses_device_supports_haptics(value, device_shape, meter) {
                        return true;
                    }
                }
                Step::If { condition, then, otherwise, .. } => {
                    if expr_uses_device_supports_haptics(condition, device_shape, meter) {
                        return true;
                    }
                    stack.push(then);
                    if let Some(otherwise) = otherwise {
                        stack.push(otherwise);
                    }
                }
                Step::Match { subject, cases, .. } => {
                    if expr_uses_device_supports_haptics(subject, device_shape, meter) {
                        return true;
                    }
                    for case in meter.each(cases) {
                        stack.push(&case.steps);
                    }
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    for arg in meter.each(arguments) {
                        if expr_uses_device_supports_haptics(&arg.value, device_shape, meter) {
                            return true;
                        }
                    }
                }
                Step::Action { arguments, .. } | Step::Prop { arguments, .. } => {
                    for arg in meter.each(arguments) {
                        if expr_uses_device_supports_haptics(arg, device_shape, meter) {
                            return true;
                        }
                    }
                }
                Step::Haptic { preset, intensity, .. } => {
                    if expr_uses_device_supports_haptics(preset, device_shape, meter)
                        || intensity.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter))
                    {
                        return true;
                    }
                }
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => {}
            }
        }
    }
    false
}

fn shown_uses_device_supports_haptics(shown: &Shown, device_shape: ShapeId, meter: &Meter) -> bool {
    let mut stack = vec![shown];
    while let Some(cur) = stack.pop() {
        meter.charge(1);
        match cur {
            Shown::Bound(expr) | Shown::Fixed(expr) => {
                if expr_uses_device_supports_haptics(expr, device_shape, meter) {
                    return true;
                }
            }
            Shown::Chosen { condition, then, otherwise } => {
                if expr_uses_device_supports_haptics(condition, device_shape, meter) {
                    return true;
                }
                stack.push(then);
                stack.push(otherwise);
            }
            Shown::Apart(items) => {
                for item in meter.each(items) {
                    stack.push(item);
                }
            }
            _ => {}
        }
    }
    false
}

fn content_uses_device_supports_haptics(content: &Content, device_shape: ShapeId, meter: &Meter) -> bool {
    expr_uses_device_supports_haptics(content.expr(), device_shape, meter)
}

fn press_uses_device_supports_haptics(press: &Press, device_shape: ShapeId, meter: &Meter) -> bool {
    let args = match press {
        Press::Action { arguments, .. } | Press::Prop { arguments, .. } => arguments,
    };
    meter.each(args).any(|arg| expr_uses_device_supports_haptics(arg, device_shape, meter))
}

fn fills_use_device_supports_haptics(fills: &[Fill], device_shape: ShapeId, meter: &Meter) -> bool {
    for fill in meter.each(fills) {
        match fill {
            Fill::Value(expr) => {
                if expr_uses_device_supports_haptics(expr, device_shape, meter) {
                    return true;
                }
            }
            Fill::Action { leading, .. } | Fill::Prop { leading, .. } => {
                if meter.each(leading).any(|arg| expr_uses_device_supports_haptics(arg, device_shape, meter)) {
                    return true;
                }
            }
            Fill::Request { .. } => {}
        }
    }
    false
}

fn attr_uses_device_supports_haptics(attr: &crate::checked::AttributeDecl, device_shape: ShapeId, meter: &Meter) -> bool {
    let crate::checked::AttributeDecl { span: _, name: _, value, from: _, disabled, lines: _ } = attr;
    shown_uses_device_supports_haptics(value, device_shape, meter)
        || disabled.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
}

fn shader_inputs_use_device_supports_haptics(inputs: &[crate::checked::ShaderInput], device_shape: ShapeId, meter: &Meter) -> bool {
    for input in meter.each(inputs) {
        match &input.value {
            crate::checked::ShaderInputValue::Value(shown) => {
                if shown_uses_device_supports_haptics(shown, device_shape, meter) {
                    return true;
                }
            }
            crate::checked::ShaderInputValue::ImageChoices(expr, _)
            | crate::checked::ShaderInputValue::VideoChoices(expr, _) => {
                if expr_uses_device_supports_haptics(expr, device_shape, meter) {
                    return true;
                }
            }
            crate::checked::ShaderInputValue::Vec(_)
            | crate::checked::ShaderInputValue::Image(_)
            | crate::checked::ShaderInputValue::Video(_) => {}
        }
    }
    false
}

fn use_uses_device_supports_haptics<'a>(
    used: &'a crate::checked::UseDecl,
    device_shape: ShapeId,
    meter: &Meter,
    node_stack: &mut Vec<&'a ViewNode>,
) -> bool {
    let crate::checked::UseDecl {
        span: _,
        name: _,
        component: _,
        id: _,
        shared_element,
        fills,
        attributes,
        scheme: _,
        server: _,
        children,
        named_slots,
        overrides,
        slot_fill,
        slot_target: _,
        named_slot_targets: _,
        placement_carrier: _,
    } = used;
    if fills_use_device_supports_haptics(fills, device_shape, meter)
        || shared_element.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
        || slot_fill.as_ref().is_some_and(|(_, fills)| fills_use_device_supports_haptics(fills, device_shape, meter))
    {
        return true;
    }
    for attr in meter.each(attributes) {
        if attr_uses_device_supports_haptics(attr, device_shape, meter) {
            return true;
        }
    }
    for ov in meter.each(overrides) {
        for attr in meter.each(&ov.attributes) {
            if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                return true;
            }
        }
        if let Some(press) = &ov.press {
            let args = match press {
                crate::checked::Press::Action { arguments, .. }
                | crate::checked::Press::Prop { arguments, .. } => arguments,
            };
            if meter.each(args).any(|arg| expr_uses_device_supports_haptics(arg, device_shape, meter)) {
                return true;
            }
        }
    }
    for child in meter.each(children) {
        node_stack.push(child);
    }
    for slot_fill in meter.each(named_slots) {
        for child in meter.each(&slot_fill.nodes) {
            node_stack.push(child);
        }
    }
    false
}

fn view_uses_device_supports_haptics(nodes: &[ViewNode], device_shape: ShapeId, meter: &Meter) -> bool {
    let mut node_stack: Vec<&ViewNode> = Vec::new();
    let mut elem_stack: Vec<&crate::checked::ElementDecl> = Vec::new();
    for node in meter.each(nodes) {
        node_stack.push(node);
    }
    loop {
        meter.charge(1);
        if let Some(el) = elem_stack.pop() {
            let crate::checked::ElementDecl {
                span: _,
                tag: _,
                id: _,
                shared_element,
                content,
                attributes,
                class: _,
                disabled,
                press,
                swiperight,
                swipeleft,
                swipeup,
                swipedown,
                swipe_mode: _,
                swipe_threshold: _,
                drag_cross_axis: _,
                scroll_axis: _,
                scroll,
                input,
                toggle,
                slider,
                select,
                option,
                progress,
                appearance: _,
                scheme: _,
                status_bar,
                home_bar,
                picture: _,
                picture_placeholder: _,
                picture_choices,
                runtime_picture,
                video,
                canvas,
                shader,
                shader_effects,
                shader_paint,
                model3d,
                scene3d,
                symbol: _,
                svg,
                part,
                face,
                face_from,
                raw_border_widths,
                run_inherited: _,
                run_own_attributes,
                animation: _,
                enter_animation: _,
                exit_animation: _,
                animationend,
                animationcue,
                transitionend,
                scroll_timeline: _,
                drag_timeline: _,
                anchor: _,
                overlay,
                focus,
                blur,
                roles: _,
                run: _,
                joins: _,
                exit_joins: _,
                graphics_keys: _,
                children,
                tags: _,
                app,
            } = el;
            if content.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                || disabled.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                || shared_element.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                || status_bar.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                || home_bar.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                || press.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || swiperight.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || swipeleft.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || swipeup.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || swipedown.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || animationend.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || animationcue.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || transitionend.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || focus.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                || blur.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || overlay.as_ref().and_then(|o| o.dismiss.as_ref()).is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                || picture_choices.as_ref().is_some_and(|p| expr_uses_device_supports_haptics(&p.expr, device_shape, meter))
                || runtime_picture.as_ref().is_some_and(|p| expr_uses_device_supports_haptics(&p.expr, device_shape, meter))
            {
                return true;
            }
            for attr in meter.each(attributes) {
                if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                    return true;
                }
            }
            if let crate::checked::FaceDecl::Running { slant: Some(slant), .. } = face
                && attr_uses_device_supports_haptics(slant, device_shape, meter)
            {
                return true;
            }
            for attr in meter.each(face_from) {
                if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                    return true;
                }
            }
            for attr in meter.each(raw_border_widths) {
                if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                    return true;
                }
            }
            for attr in meter.each(run_own_attributes) {
                if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                    return true;
                }
            }
            if let Some(crate::checked::InputDecl { value, change, submit, placeholder, maxlength: _, kind: _, autofocus: _, autocomplete: _, return_key: _, appearance: _ }) = input
                && (content_uses_device_supports_haptics(value, device_shape, meter)
                    || placeholder.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                    || change.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                    || submit.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)))
            {
                return true;
            }
            if let Some(crate::checked::ScrollControlDecl { snap: _, snap_align: _, index, change, scroll_to }) = scroll
                && (index.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                    || scroll_to.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                    || change.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)))
            {
                return true;
            }
            if let Some(crate::checked::ToggleDecl { checked, change, appearance: _ }) = toggle
                && (content_uses_device_supports_haptics(checked, device_shape, meter)
                    || change.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)))
            {
                return true;
            }
            if let Some(crate::checked::SliderDecl { value, min, max, step, change, appearance: _ }) = slider
                && (content_uses_device_supports_haptics(value, device_shape, meter)
                    || content_uses_device_supports_haptics(min, device_shape, meter)
                    || content_uses_device_supports_haptics(max, device_shape, meter)
                    || step.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                    || change.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)))
            {
                return true;
            }
            if let Some(crate::checked::SelectDecl { value, placeholder, change, appearance: _ }) = select
                && (content_uses_device_supports_haptics(value, device_shape, meter)
                    || placeholder.as_ref().is_some_and(|c| content_uses_device_supports_haptics(c, device_shape, meter))
                    || change.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)))
            {
                return true;
            }
            if let Some(crate::checked::OptionDecl { value, label }) = option
                && (content_uses_device_supports_haptics(value, device_shape, meter)
                    || content_uses_device_supports_haptics(label, device_shape, meter))
            {
                return true;
            }
            if let Some(crate::checked::ProgressDecl { value, max }) = progress
                && (content_uses_device_supports_haptics(value, device_shape, meter)
                    || content_uses_device_supports_haptics(max, device_shape, meter))
            {
                return true;
            }
            if let Some(crate::checked::Video {
                source,
                poster,
                autoplay: _,
                paused,
                muted,
                looping,
                volume,
                audio: _,
                playback_rate,
                current_time,
                ended,
                pause,
                playing,
                timeupdate,
                durationchange,
                fit: _,
            }) = video
            {
                let source_uses = match source {
                    crate::checked::VideoSource::Empty | crate::checked::VideoSource::One(_) => false,
                    crate::checked::VideoSource::Choices(expr, _) | crate::checked::VideoSource::Runtime(expr) => {
                        expr_uses_device_supports_haptics(expr, device_shape, meter)
                    }
                };
                let poster_uses = poster.as_ref().is_some_and(|p| match p {
                    crate::checked::VideoPoster::One(_) => false,
                    crate::checked::VideoPoster::Choices(expr, _) | crate::checked::VideoPoster::Runtime(expr) => {
                        expr_uses_device_supports_haptics(expr, device_shape, meter)
                    }
                });
                if source_uses
                    || poster_uses
                    || paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || muted.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || looping.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || volume.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || playback_rate.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || current_time.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || ended.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                    || pause.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                    || playing.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                    || timeupdate.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                    || durationchange.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter))
                {
                    return true;
                }
            }
            if let Some(crate::checked::Canvas { script: _, shaders: _, audio_processors: _, inputs, events, has_haptics: _ }) = canvas {
                for input in meter.each(inputs) {
                    if let crate::checked::CanvasInputValue::Value(shown) = &input.value
                        && shown_uses_device_supports_haptics(shown, device_shape, meter)
                    {
                        return true;
                    }
                }
                for ev in meter.each(events) {
                    if ev.action.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)) {
                        return true;
                    }
                }
            }
            if let Some(crate::checked::Shader { path: _, geometry: _, paused, time_scale, feedback: _, depth, resolution_scale, inputs }) = shader
                && (paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || time_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || depth.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || resolution_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || shader_inputs_use_device_supports_haptics(inputs, device_shape, meter))
            {
                return true;
            }
            for effect in meter.each(shader_effects) {
                let crate::checked::ShaderEffect {
                    span: _,
                    id: _,
                    path: _,
                    enabled,
                    max_sample_offset,
                    geometry: _,
                    paused,
                    time_scale,
                    resolution_scale,
                    inputs,
                } = effect;
                if enabled.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || max_sample_offset.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || time_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || resolution_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || shader_inputs_use_device_supports_haptics(inputs, device_shape, meter)
                {
                    return true;
                }
            }
            if let Some(crate::checked::ShaderPaint { span: _, id: _, path: _, uses_stroke_uv: _, opacity, paused, time_scale, inputs }) = shader_paint
                && (opacity.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || time_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || shader_inputs_use_device_supports_haptics(inputs, device_shape, meter))
            {
                return true;
            }
            if let Some(crate::checked::Model3d {
                source: _,
                yaw,
                pitch,
                distance,
                fov,
                orbit,
                auto_rotate,
                environment: _,
                exposure,
                tone_mapping: _,
                clip,
                clip_time,
                paused,
                shadow,
            }) = model3d
                && (yaw.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || pitch.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || distance.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || fov.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || orbit.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || auto_rotate.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || exposure.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || clip.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || clip_time.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || shadow.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter)))
            {
                return true;
            }
            if let Some(scene3d) = scene3d {
                let crate::checked::Scene3d {
                    script: _,
                    models: _,
                    materials: _,
                    images: _,
                    audio: _,
                    audio_processors: _,
                    paused,
                    time_scale,
                    environment,
                    exposure,
                    tone_mapping: _,
                    shadow: _,
                    resolution_scale,
                    reduce_motion: _,
                    inputs,
                    events,
                    has_haptics: _,
                } = scene3d.as_ref();
                let env_uses = environment.as_ref().is_some_and(|env| match env {
                    crate::checked::Scene3dEnvironment::Fixed(_) => false,
                    crate::checked::Scene3dEnvironment::Bound(expr) => expr_uses_device_supports_haptics(expr, device_shape, meter),
                });
                if env_uses
                    || paused.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || time_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || exposure.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                    || resolution_scale.as_ref().is_some_and(|s| shown_uses_device_supports_haptics(s, device_shape, meter))
                {
                    return true;
                }
                for input in meter.each(inputs) {
                    if let crate::checked::Scene3dInputValue::Value(shown) = &input.value
                        && shown_uses_device_supports_haptics(shown, device_shape, meter)
                    {
                        return true;
                    }
                }
                for ev in meter.each(events) {
                    if ev.action.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)) {
                        return true;
                    }
                }
            }
            if let Some(app) = app {
                let crate::checked::AppElementDecl {
                    host_module_tag: _,
                    host_module_is_widget: _,
                    hatch: _,
                    popover: _,
                    popover_span: _,
                    popover_target: _,
                    popover_target_span: _,
                    command_for: _,
                    command_for_span: _,
                    command: _,
                    command_span: _,
                    data_attrs,
                    events,
                } = app.as_ref();
                for data_attr in meter.each(data_attrs) {
                    if shown_uses_device_supports_haptics(&data_attr.value, device_shape, meter) {
                        return true;
                    }
                }
                for ev in meter.each(events) {
                    if press_uses_device_supports_haptics(&ev.press, device_shape, meter) {
                        return true;
                    }
                }
            }
            if let Some(svg) = svg {
                for svg_part in meter.each(&svg.parts) {
                    elem_stack.push(svg_part);
                }
            }
            if let Some(part) = part {
                for sub_part in meter.each(&part.parts) {
                    elem_stack.push(sub_part);
                }
            }
            for child in meter.each(children) {
                node_stack.push(child);
            }
            continue;
        }
        let Some(node) = node_stack.pop() else {
            break;
        };
        match node {
            ViewNode::Element(el) => elem_stack.push(el),
            ViewNode::Use(used) => {
                if use_uses_device_supports_haptics(used, device_shape, meter, &mut node_stack) {
                    return true;
                }
            }
            ViewNode::For(loop_node) => {
                let crate::checked::ForDecl { span: _, name: _, index: _, list, item: _, key, row, body, inline: _ } = loop_node;
                if expr_uses_device_supports_haptics(list, device_shape, meter)
                    || expr_uses_device_supports_haptics(key, device_shape, meter)
                    || use_uses_device_supports_haptics(row, device_shape, meter, &mut node_stack)
                {
                    return true;
                }
                for child in meter.each(body) {
                    node_stack.push(child);
                }
            }
            ViewNode::If { condition, then, otherwise, .. } => {
                if expr_uses_device_supports_haptics(condition, device_shape, meter) {
                    return true;
                }
                node_stack.push(then);
                if let Some(otherwise) = otherwise {
                    node_stack.push(otherwise);
                }
            }
            ViewNode::Match { arm, cases, .. } => {
                if expr_uses_device_supports_haptics(arm, device_shape, meter) {
                    return true;
                }
                for case in meter.each(cases) {
                    node_stack.push(&case.shows);
                }
            }
            ViewNode::Children { .. } => {}
        }
    }
    false
}

/// Identifies `nux/app`'s `Device` shape and whether the program reads
/// `device.supportsHaptics` (or constructs/exposes `Device` outside the
/// `nux/app` `device` resource).
fn device_supports_haptics_analysis(program: &Checked, meter: &Meter) -> (Option<ShapeId>, bool) {
    let mut device_resource_idx = None;
    let mut device_shape = None;
    for (idx, resource) in meter.each(program.resources.iter().enumerate()) {
        if resource.name.text == crate::library::CONNECTION.1
            && program.files.get(resource.file.0).is_some_and(|f| f.path == crate::library::CONNECTION.0)
            && let Ty::Shape(shape) = resource.ty
        {
            device_resource_idx = Some(idx);
            device_shape = Some(shape);
            break;
        }
    }
    let Some(device_shape) = device_shape else {
        return (None, false);
    };
    // If any extern, send, other resource, or another shape's field exposes `Device`,
    // keep the full 4-field shape so external boundaries always match the declared schema.
    for (idx, resource) in meter.each(program.resources.iter().enumerate()) {
        if Some(idx) != device_resource_idx && ty_mentions_shape(&resource.ty, device_shape, meter) {
            return (Some(device_shape), true);
        }
    }
    for ext in meter.each(&program.externs) {
        if ext.answer.as_ref().is_some_and(|ty| ty_mentions_shape(ty, device_shape, meter))
            || meter.each(&ext.parameters).any(|p| ty_mentions_shape(&p.ty, device_shape, meter))
        {
            return (Some(device_shape), true);
        }
    }
    for send in meter.each(&program.sends) {
        if meter.each(&send.parameters).any(|p| ty_mentions_shape(&p.ty, device_shape, meter)) {
            return (Some(device_shape), true);
        }
    }
    for (idx, shape) in meter.each(program.shapes.iter().enumerate()) {
        if idx != device_shape.0 && meter.each(&shape.fields).any(|f| ty_mentions_shape(&f.ty, device_shape, meter)) {
            return (Some(device_shape), true);
        }
    }
    for func in meter.each(&program.functions) {
        if expr_uses_device_supports_haptics(&func.body, device_shape, meter) {
            return (Some(device_shape), true);
        }
    }
    for fact in meter.each(&program.facts) {
        if expr_uses_device_supports_haptics(&fact.value, device_shape, meter) {
            return (Some(device_shape), true);
        }
    }
    for block in meter.each(&program.keyframes) {
        for frame in meter.each(&block.frames) {
            for key in meter.each(&frame.keys) {
                if let crate::checked::KeyValue::Look(crate::checked::Keyed::Worked(expr)) = &key.value
                    && expr_uses_device_supports_haptics(expr, device_shape, meter)
                {
                    return (Some(device_shape), true);
                }
            }
        }
        for heading in meter.each(&block.headings) {
            for frame in meter.each(&heading.frames) {
                for key in meter.each(&frame.keys) {
                    if let crate::checked::KeyValue::Look(crate::checked::Keyed::Worked(expr)) = &key.value
                        && expr_uses_device_supports_haptics(expr, device_shape, meter)
                    {
                        return (Some(device_shape), true);
                    }
                }
            }
        }
    }
    for matched in meter.each(&program.matched) {
        if let Some(expr) = matched
            && expr_uses_device_supports_haptics(expr, device_shape, meter)
        {
            return (Some(device_shape), true);
        }
    }
    for body in meter.each(&program.steps) {
        if steps_use_device_supports_haptics(&body.steps, device_shape, meter)
            || body.answer.as_ref().is_some_and(|expr| expr_uses_device_supports_haptics(expr, device_shape, meter))
        {
            return (Some(device_shape), true);
        }
    }
    for comp in meter.each(&program.components) {
        for hearing in meter.each(&comp.hearings) {
            if meter.each(&hearing.values).any(|v| ty_mentions_shape(&v.ty, device_shape, meter)) {
                return (Some(device_shape), true);
            }
        }
        for state in meter.each(&comp.states) {
            if expr_uses_device_supports_haptics(&state.value, device_shape, meter) {
                return (Some(device_shape), true);
            }
        }
        for derive in meter.each(&comp.derives) {
            if expr_uses_device_supports_haptics(&derive.value, device_shape, meter) {
                return (Some(device_shape), true);
            }
        }
        for read in meter.each(&comp.reads) {
            if read.when.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter))
                || meter.each(&read.arguments).any(|a| expr_uses_device_supports_haptics(&a.value, device_shape, meter))
            {
                return (Some(device_shape), true);
            }
        }
        for action in meter.each(&comp.actions) {
            if steps_use_device_supports_haptics(&action.steps, device_shape, meter) {
                return (Some(device_shape), true);
            }
        }
        for task in meter.each(&comp.tasks) {
            if expr_uses_device_supports_haptics(&task.when, device_shape, meter)
                || task.key.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter))
            {
                return (Some(device_shape), true);
            }
        }
        for host_tag in meter.each(&comp.host_tags) {
            for attr in meter.each(&host_tag.placement) {
                if attr_uses_device_supports_haptics(attr, device_shape, meter) {
                    return (Some(device_shape), true);
                }
            }
        }
        if let Some(router) = &comp.router {
            for route in meter.each(&router.routes) {
                if fills_use_device_supports_haptics(&route.fills, device_shape, meter) {
                    return (Some(device_shape), true);
                }
            }
        }
        if let Some(animator) = &comp.animator {
            for layer in meter.each(&animator.layers) {
                if let Some(crate::checked::LayerMix::Expr(expr)) = &layer.mix
                    && expr_uses_device_supports_haptics(expr, device_shape, meter)
                {
                    return (Some(device_shape), true);
                }
                for mv in meter.each(&layer.entry) {
                    if mv.when.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter)) {
                        return (Some(device_shape), true);
                    }
                }
                for mv in meter.each(&layer.any) {
                    if mv.when.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter)) {
                        return (Some(device_shape), true);
                    }
                }
                for state in meter.each(&layer.states) {
                    let crate::checked::AnimatorStateDecl { span: _, name: _, kind, entered, random: _, reset: _, moves } = state;
                    if entered.as_ref().is_some_and(|p| press_uses_device_supports_haptics(p, device_shape, meter)) {
                        return (Some(device_shape), true);
                    }
                    for mv in meter.each(moves) {
                        if mv.when.as_ref().is_some_and(|e| expr_uses_device_supports_haptics(e, device_shape, meter)) {
                            return (Some(device_shape), true);
                        }
                    }
                    match kind {
                        crate::checked::AnimatorStateKind::Blend1D { by, .. } => {
                            if expr_uses_device_supports_haptics(by, device_shape, meter) {
                                return (Some(device_shape), true);
                            }
                        }
                        crate::checked::AnimatorStateKind::BlendDirect { entries } => {
                            for entry in meter.each(entries) {
                                if let crate::checked::MixWeight::Expr(expr) = &entry.weight
                                    && expr_uses_device_supports_haptics(expr, device_shape, meter)
                                {
                                    return (Some(device_shape), true);
                                }
                            }
                        }
                        crate::checked::AnimatorStateKind::Animation { .. }
                        | crate::checked::AnimatorStateKind::Empty { .. } => {}
                    }
                }
            }
        }
        if view_uses_device_supports_haptics(&comp.view, device_shape, meter) {
            return (Some(device_shape), true);
        }
    }
    (Some(device_shape), false)
}

/// Transitive fixed-point over all component actions and action props to
/// determine which `press=` / `change=` handlers execute `Step::Haptic`
/// (driving automatic `LayoutCssStyle.hapticPrepare` emission).
fn haptic_prepare_analysis<'p>(program: &'p Checked, meter: &Meter) -> (Vec<Vec<bool>>, Vec<Vec<bool>>) {
    let mut actions: Vec<Vec<bool>> = Vec::new();
    let mut props: Vec<Vec<bool>> = Vec::new();
    for comp in meter.each(&program.components) {
        let mut comp_acts = Vec::new();
        for action in meter.each(&comp.actions) {
            comp_acts.push(steps_contain_haptic(&action.steps, meter));
        }
        actions.push(comp_acts);
        let mut comp_props = Vec::new();
        for _ in meter.each(&comp.props) {
            comp_props.push(false);
        }
        props.push(comp_props);
    }
    // Collect all call-site fill bindings: `(caller_comp, callee_comp, prop_idx, fill_target)`.
    let mut prop_edges: Vec<(usize, usize, usize, bool, usize)> = Vec::new();
    for (caller_idx, comp) in meter.each(program.components.iter().enumerate()) {
        if let Some(router) = &comp.router {
            for route in meter.each(&router.routes) {
                for (prop_idx, fill) in meter.each(route.fills.iter().enumerate()) {
                    match fill {
                        Fill::Action { action, .. } => prop_edges.push((caller_idx, route.component.0, prop_idx, true, *action)),
                        Fill::Prop { prop, .. } => prop_edges.push((caller_idx, route.component.0, prop_idx, false, *prop)),
                        _ => {}
                    }
                }
            }
        }
        let mut collect_use_edges = |used: &'p crate::checked::UseDecl, stack: &mut Vec<&'p ViewNode>| {
            for (prop_idx, fill) in meter.each(used.fills.iter().enumerate()) {
                match fill {
                    Fill::Action { action, .. } => prop_edges.push((caller_idx, used.component.0, prop_idx, true, *action)),
                    Fill::Prop { prop, .. } => prop_edges.push((caller_idx, used.component.0, prop_idx, false, *prop)),
                    _ => {}
                }
            }
            if let Some((slot_comp, fills)) = &used.slot_fill {
                for (prop_idx, fill) in meter.each(fills.iter().enumerate()) {
                    match fill {
                        Fill::Action { action, .. } => prop_edges.push((caller_idx, slot_comp.0, prop_idx, true, *action)),
                        Fill::Prop { prop, .. } => prop_edges.push((caller_idx, slot_comp.0, prop_idx, false, *prop)),
                        _ => {}
                    }
                }
            }
            for child in meter.each(&used.children) {
                stack.push(child);
            }
            for slot_fill in meter.each(&used.named_slots) {
                for child in meter.each(&slot_fill.nodes) {
                    stack.push(child);
                }
            }
        };
        let mut stack: Vec<&'p ViewNode> = Vec::new();
        for node in meter.each(&comp.view) {
            stack.push(node);
        }
        while let Some(node) = stack.pop() {
            meter.charge(1);
            match node {
                ViewNode::Element(el) => {
                    for child in meter.each(&el.children) {
                        stack.push(child);
                    }
                }
                ViewNode::Use(used) => {
                    collect_use_edges(used, &mut stack);
                }
                ViewNode::For(loop_node) => {
                    collect_use_edges(&loop_node.row, &mut stack);
                    for child in meter.each(&loop_node.body) {
                        stack.push(child);
                    }
                }
                ViewNode::If { then, otherwise, .. } => {
                    stack.push(then);
                    if let Some(otherwise) = otherwise {
                        stack.push(otherwise);
                    }
                }
                ViewNode::Match { cases, .. } => {
                    for case in meter.each(cases) {
                        stack.push(&case.shows);
                    }
                }
                ViewNode::Children { .. } => {}
            }
        }
    }
    // Fixed-point propagation: bounded by total actions + props (at most one pass per newly set bit).
    let mut changed = true;
    while changed {
        meter.charge(1);
        changed = false;
        for (comp_idx, comp) in meter.each(program.components.iter().enumerate()) {
            for (act_idx, action) in meter.each(comp.actions.iter().enumerate()) {
                if actions.get(comp_idx).and_then(|a| a.get(act_idx)).copied().unwrap_or(false) {
                    continue;
                }
                let (Some(comp_acts), Some(comp_props)) = (actions.get(comp_idx), props.get(comp_idx)) else {
                    continue;
                };
                if steps_reach_haptic(&action.steps, comp_acts, comp_props, meter) {
                    if let Some(slot) = actions.get_mut(comp_idx).and_then(|a| a.get_mut(act_idx)) {
                        *slot = true;
                        changed = true;
                    }
                }
            }
        }
        for &(caller_idx, callee_idx, prop_idx, is_action, target_idx) in meter.each(&prop_edges) {
            let source_has = if is_action {
                actions.get(caller_idx).and_then(|a| a.get(target_idx)).copied().unwrap_or(false)
            } else {
                props.get(caller_idx).and_then(|p| p.get(target_idx)).copied().unwrap_or(false)
            };
            if source_has
                && let Some(slot) = props.get_mut(callee_idx).and_then(|p| p.get_mut(prop_idx))
                && !*slot
            {
                *slot = true;
                changed = true;
            }
        }
    }
    (actions, props)
}

fn steps_reach_haptic(steps: &[Step], comp_actions: &[bool], comp_props: &[bool], meter: &Meter) -> bool {
    let mut stack: Vec<&[Step]> = vec![steps];
    while let Some(slice) = stack.pop() {
        meter.charge(1);
        for step in meter.each(slice) {
            match step {
                Step::Haptic { .. } => return true,
                Step::Action { action, .. } if comp_actions.get(*action).copied().unwrap_or(false) => return true,
                Step::Prop { prop, .. } if comp_props.get(*prop).copied().unwrap_or(false) => return true,
                Step::If { then, otherwise, .. } => {
                    stack.push(then);
                    if let Some(otherwise) = otherwise {
                        stack.push(otherwise);
                    }
                }
                Step::Match { cases, .. } => {
                    for case in meter.each(cases) {
                        stack.push(&case.steps);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    /// The emitter's sources, each up to its tests, and the warnings',
    /// found where the emitter finishes a plan.
    const SOURCES: [(&str, &str); 22] = [
        ("mod.rs", include_str!("mod.rs")),
        ("bound.rs", include_str!("bound.rs")),
        ("look.rs", include_str!("look.rs")),
        ("moves.rs", include_str!("moves.rs")),
        ("saved.rs", include_str!("saved.rs")),
        ("scene.rs", include_str!("scene.rs")),
        ("element.rs", include_str!("element.rs")),
        ("code.rs", include_str!("code.rs")),
        ("expr.rs", include_str!("expr.rs")),
        ("identity.rs", include_str!("identity.rs")),
        ("known.rs", include_str!("known.rs")),
        ("types.rs", include_str!("types.rs")),
        ("typing.rs", include_str!("typing.rs")),
        ("view.rs", include_str!("view.rs")),
        ("test.rs", include_str!("test.rs")),
        ("../warnings.rs", include_str!("../warnings.rs")),
        ("../warnings/move_nothing_flies.rs", include_str!("../warnings/move_nothing_flies.rs")),
        ("../warnings/move_transfer_breaks.rs", include_str!("../warnings/move_transfer_breaks.rs")),
        ("../warnings/svg_group_opacity.rs", include_str!("../warnings/svg_group_opacity.rs")),
        ("../warnings/text_ellipsis_wraps.rs", include_str!("../warnings/text_ellipsis_wraps.rs")),
        ("../warnings/media_unused_resource.rs", include_str!("../warnings/media_unused_resource.rs")),
        ("../warnings/unused_component.rs", include_str!("../warnings/unused_component.rs")),
    ];

    /// What starts a loop, or walks or allocates by a count that may not be
    /// the text's: the checker's list ([`crate::check::meter`]).
    const LOOPS: [&str; 16] = [
        ".iter()", ".iter_mut()", ".into_iter()", ".chars()", ".zip(", ".flat_map(", ".windows(", ".keys()", ".values()",
        ".drain(", ".extend(", ".to_vec()", ".sort", "with_capacity(", ".repeat(", ".join(",
    ];

    fn passes(line: &str) -> bool {
        line.contains("each(") || line.contains("charge(") || line.contains("unmetered:")
    }

    fn loops(code: &str) -> bool {
        let trimmed = code.trim_start();
        let for_loop = (trimmed.starts_with("for ") && trimmed.contains(" in "))
            || trimmed.starts_with("while ")
            || trimmed.starts_with("loop {");
        let repeated = code.contains("vec![") && code.contains("; ");
        for_loop || repeated || LOOPS.iter().any(|pattern| code.contains(pattern))
    }

    /// As the checker's own test: every loop of the emitter charges the
    /// meter, goes through it, or says on the line why it need not.
    #[test]
    fn every_loop_in_the_emitter_charges_the_meter() {
        let mut uncharged = Vec::new();
        for (file, source) in SOURCES {
            let lines: Vec<&str> = source.lines().take_while(|line| !line.starts_with("#[cfg(test)]")).collect();
            for (index, line) in lines.iter().enumerate() {
                let code = line.split("//").next().unwrap_or_default();
                if code.trim().is_empty() || !loops(code) {
                    continue;
                }
                let before = index.checked_sub(1).and_then(|before| lines.get(before)).copied().unwrap_or_default();
                let after = lines.get(index.saturating_add(1)).copied().unwrap_or_default();
                let head = code.trim_end().ends_with('{');
                let charged_before = before.contains("charge(") || before.contains("unmetered:");
                let charged_first = head && after.contains("charge(");
                if !(passes(line) || charged_before || charged_first) {
                    uncharged.push(format!("{file}:{}: {}", index.saturating_add(1), line.trim()));
                }
            }
        }
        assert!(uncharged.is_empty(), "loops that do not charge the meter:\n{}", uncharged.join("\n"));
    }

    /// Two files each declare the same `count` externs and sends. Each
    /// second declaration is refused (`host.one_name`) naming the first
    /// file, and the work of finding it is the index made once and one
    /// look-up for each refusal: four times the names cost about four
    /// times the work, where a walk of every declaration for each refusal
    /// costs sixteen times.
    #[test]
    #[allow(clippy::arithmetic_side_effects, clippy::panic)]
    fn the_other_declaration_of_very_many_names_is_found_in_linear_work() {
        use super::{Emit, Named};
        use crate::check::meter::Meter;
        use crate::{Header, check};

        let header = Header { app: "app", experience: "names", version: 1 };
        let spent = |count: usize| -> u64 {
            let declared: String = std::iter::once("shape R\n  ok: boolean\n".to_string())
                .chain((0..count).map(|i| format!("send e{i}(): R  needs client\nsend s{i}()  needs server\n")))
                .collect();
            let files = [("main.pr", "component App\n"), ("a.pr", declared.as_str()), ("b.pr", declared.as_str())];
            let program = check(&files, "main").unwrap_or_else(|refused| panic!("the program checks clean: {refused:#?}"));
            assert_eq!((program.externs.len(), program.sends.len()), (2 * count, 2 * count));
            let meter = Meter::new(u64::MAX);
            let mut emit = Emit::new(&program, &header, &meter);
            let before = meter.work().spent;
            for (index, declared) in program.externs.iter().enumerate() {
                let _ = emit.one_name(Named::Extern, index, &declared.name.text);
            }
            for (index, declared) in program.sends.iter().enumerate() {
                let _ = emit.one_name(Named::Send, index, &declared.name.text);
            }
            assert_eq!(emit.refusals.len(), 2 * count);
            // Each names the declaration in `a`, the file first in path
            // order, as its other place.
            for refused in &emit.refusals {
                let others: Vec<_> = refused.also.iter().map(|seen| program.files.get(seen.file).map(|file| file.path.as_str())).collect();
                assert_eq!(others, [Some("a")], "{}", refused.message);
            }
            meter.work().spent - before
        };
        let (small, large) = (spent(500), spent(2000));
        assert!(large < 6 * small, "500 names twice: {small} units; 2000 names twice: {large}");
    }

    /// `host.one_name` says the word the refused declaration is written
    /// with: `source` for a source, `send` for a send with an answer type.
    #[test]
    #[allow(clippy::panic)]
    fn one_name_says_the_word_that_declared_it() {
        use super::{Emit, Named};
        use crate::check::meter::Meter;
        use crate::{Header, check};

        let header = Header { app: "app", experience: "names", version: 1 };
        for (declared, word) in [("source e(): R  needs client\n", "source"), ("send e(): R  needs client\n", "send")] {
            let text = format!("shape R\n  ok: boolean\n{declared}");
            let files = [("main.pr", "component App\n"), ("a.pr", text.as_str()), ("b.pr", text.as_str())];
            let program = check(&files, "main").unwrap_or_else(|refused| panic!("the program checks clean: {refused:#?}"));
            let meter = Meter::new(u64::MAX);
            let mut emit = Emit::new(&program, &header, &meter);
            for (index, declared) in program.externs.iter().enumerate() {
                let _ = emit.one_name(Named::Extern, index, &declared.name.text);
            }
            let messages: Vec<&str> = emit.refusals.iter().map(|refused| refused.message.as_str()).collect();
            let expected = format!("the host knows a `{word}` by its name alone, and `e` is also declared in `a`: rename one of them");
            assert_eq!(messages, [expected.as_str()]);
        }
    }
}
