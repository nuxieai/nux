//! The steps beneath `send server` lines, written as the server program: a
//! plan of its own, with its own string pool, types and rows, loaded as the
//! server loads it before it is returned.
//!
//! A body of steps is written as an action's body is, through the same
//! [`Code`] and the same expression and line writers ([`Emit::expr_as`],
//! [`Emit::steps`]). What is new here is only what is new in steps:
//!
//! - **The entry.** Each send with steps is an entry that answers it
//!   ([`primer_plan::Builder::answering`]), whose action receives the send's
//!   parameters.
//! - **The cut.** A `let` that waits for an answer is a send into a
//!   mutation of the server program's record, and the action ends there;
//!   the lines after it, through the blocks around it, are the action its
//!   mutation runs when the answer lands (its `then`). An `if` that holds
//!   such a `let` is written with each of its branches running on to the
//!   end of the steps, so the lines after the `if` are written once for
//!   each way of reaching them; the checker counts them the same way and
//!   refuses past a limit (`limit.steps_size`). A `then` reached from two
//!   places is written once.
//! - **Where the steps' values live.** Each action holds every local of
//!   the steps (the send's parameters, then each `let`) in a local of its
//!   own ([`Cx::frame`], as code worked out in place holds what it
//!   receives). A parameter and each `let` worked out in place are also
//!   kept in a slot of the record; a `let` that waits is kept in its
//!   mutation. Each `then` starts by setting, from them, every local in
//!   reach at its cut.
//! - **The answer.** The last line of a send with an answer type is
//!   written as a value of that type, then `answer`.
//!
//! What a send with steps is to the Experience plan does not change: its
//! row there is made only when a component's code sends it
//! ([`Emit::extern_for`]), from the same declaration
//! as this program's entry: the same name and the same answer type. The
//! row says the steps answer it. This program's rows are written by the
//! same two, so each says who answers it as the Experience plan's would: a
//! send with steps that another's steps call is answered by steps here too.

use primer_plan::{ActionId, Instr, Mode, MutationId, Plan, SlotId, Value};

use super::code::Code;
use super::test::{CompiledTest, TestKind, TestStep};
use super::typing::Holds;
use super::{At, Cx, Emit, Gen, Header, HostNameKey, Leaves, Named, Stated, Stop};
use std::collections::BTreeMap;
use crate::check::meter::Meter;
use crate::checked::{CallTestDecl, Checked, FieldDecl, Pattern, StepsDecl, StepsOf, Step, Ty, cuts_runtime};
use crate::refusals::{self as ids, Refused};
use crate::words;

/// The server program of a checked program, and its tests that start
/// with `call`, added to `tests`: none when no send has steps.
/// `named` is the Experience plan's `host_names`: an entry answers the
/// send of its name, so it is refused (`host.one_name`) as a row would be
/// for a declaration of the name other than the one that plan names.
pub(super) fn server<'p>(
    program: &'p Checked,
    header: &Header<'_>,
    meter: &'p Meter,
    tests: &mut Vec<CompiledTest>,
    named: BTreeMap<HostNameKey<'p>, usize>,
) -> Result<Option<Plan>, Refused> {
    let emitted: Vec<&StepsDecl> = program
        .steps
        .iter()
        .filter(|decl| !program.media_only_steps.contains(&decl.of))
        .collect();
    if emitted.is_empty() {
        return Ok(None);
    }
    let mut emit = Emit::new(program, header, meter);
    emit.host_names = named;
    emit.b.server_program();
    for decl in meter.each(emitted) {
        if meter.out() {
            break;
        }
        emit.body_rows(decl);
    }
    let compiled = emit.call_tests();
    let plan = emit.finish()?;
    tests.extend(compiled);
    Ok(Some(plan))
}

/// Where the rows of one body of steps are, as they are written.
struct Body<'p> {
    decl: &'p StepsDecl,
    /// The send's name, which labels its rows.
    name: &'p str,
    /// The send's answer type, for a send with one.
    answer: Option<&'p Ty>,
    /// The slot keeping each local, by its number: none for a `let` that
    /// waits, which its mutation keeps.
    slots: Vec<Option<SlotId>>,
    /// The `let` that waits each local is, by its number, if any.
    awaited: Vec<Option<usize>>,
    /// The mutation of each `let` that waits at run time; `None` for a `let`
    /// resolved at publish to a media asset.
    mutations: Vec<Option<MutationId>>,
    /// Every slot of the body: what each of its actions may write.
    writes: Vec<SlotId>,
    /// Whether the `then` of each `let` that waits is written or waiting
    /// to be, and the lines each that waits runs.
    seen: Vec<bool>,
    pending: Vec<(usize, Vec<&'p [Step]>)>,
}

/// How an action of a body starts: the entry from the send's parameters,
/// a `then` from what is in reach at its cut.
#[derive(Debug, Clone, Copy)]
enum Start {
    Entry,
    Then(usize),
}

impl<'p> Emit<'p> {
    /// One send's steps: a slot for each value kept across a cut, the
    /// entry's action, each `then`, the mutations, and the entry.
    fn body_rows(&mut self, decl: &'p StepsDecl) {
        let program = self.program;
        let (name, parameters, answer): (&'p str, &'p [FieldDecl], Option<&'p Ty>) = match decl.of {
            StepsOf::Extern(ext) => match program.externs.get(ext.0) {
                Some(declared) => (declared.name.text.as_str(), &declared.parameters, declared.answer.as_ref()),
                None => {
                    let _ = self.fault("steps of a send the program does not declare");
                    return;
                }
            },
            StepsOf::Send(send) => match program.sends.get(send.0) {
                Some(declared) => (declared.name.text.as_str(), &declared.parameters, None),
                None => {
                    let _ = self.fault("steps of a send the program does not declare");
                    return;
                }
            },
        };
        self.at = (decl.file, decl.span);
        // The host finds the entry by the send's name: one declaration.
        let named = match decl.of {
            StepsOf::Extern(ext) => (Named::Extern, ext.0),
            StepsOf::Send(send) => (Named::Send, send.0),
        };
        if self.one_name(named.0, named.1, name).is_err() {
            return;
        }
        if parameters.len() != decl.parameters {
            let _ = self.fault("steps that receive other than their send's parameters");
            return;
        }
        let count = decl.locals.len();
        let mut awaited: Vec<Option<usize>> = self.m().each(0..count).map(|_| None).collect();
        for (k, waits) in self.m().each(decl.awaited.iter().enumerate()) {
            if waits.media_asset.is_none()
                && let Some(at) = awaited.get_mut(waits.local)
            {
                *at = Some(k);
            }
        }
        let mut slots: Vec<Option<SlotId>> = Vec::new();
        for (local, ty) in self.m().each(decl.locals.iter().enumerate()) {
            let kept = awaited.get(local).copied().flatten().is_none();
            slots.push(if kept { self.kept_slot(name, local, ty) } else { None });
        }
        let base = self.mutations.len();
        let mut mutations: Vec<Option<MutationId>> = Vec::new();
        let mut next_mutation = base;
        for waits in self.m().each(&decl.awaited) {
            if waits.media_asset.is_some() {
                mutations.push(None);
                continue;
            }
            match u32::try_from(next_mutation) {
                Ok(id) => {
                    mutations.push(Some(MutationId(id)));
                    next_mutation = next_mutation.saturating_add(1);
                }
                Err(_) => {
                    let _ = self.too_large(ids::LIMIT_PLAN, "this program waits for more answers than a plan holds");
                    return;
                }
            }
        }
        let writes: Vec<SlotId> = self.m().each(&slots).flatten().copied().collect();
        let seen = self.m().each(&decl.awaited).map(|_| false).collect();
        let mut body = Body { decl, name, answer, slots, awaited, mutations, writes, seen, pending: Vec::new() };
        let entry = self.server_action(&mut body, Start::Entry, vec![&decl.steps], parameters);
        let mut thens: Vec<Option<ActionId>> = self.m().each(&decl.awaited).map(|_| None).collect();
        while let Some((k, rest)) = body.pending.pop() {
            let id = self.server_action(&mut body, Start::Then(k), rest, &[]);
            if let Some(at) = thens.get_mut(k) {
                *at = id;
            }
        }
        for (k, waits) in self.m().each(decl.awaited.iter().enumerate()) {
            if waits.media_asset.is_some() {
                continue;
            }
            let of = program.externs.get(waits.ext.0).map_or(words::REST, |source| source.name.text.as_str());
            let _ = self.answer_held(&waits.ty, of);
            let Ok(ty) = self.ty(&waits.ty) else { return };
            let label = format!("{name}.{k}");
            self.meter.charge(label.len());
            self.names(&[label.as_str()]);
            let then = thens.get(k).copied().flatten();
            let id = self.b.mutation(&label, ty, Mode::Newest, then);
            if body.mutations.get(k).copied().flatten() != Some(id) {
                let _ = self.fault("a mutation of the steps written out of order");
                return;
            }
            self.mutations.push(id);
            self.modes.push(Mode::Newest);
        }
        // The answer the caller is handed, held as its mutation holds it,
        // where the steps give it.
        if let Some(ty) = answer {
            self.at = (decl.file, decl.answer.as_ref().map_or(decl.span, |answer| answer.span));
            let _ = self.answer_held(ty, name);
        }
        let answer = match answer.map(|ty| self.ty(ty)).transpose() {
            Ok(answer) => answer,
            Err(Stop) => return,
        };
        let Some(entry) = entry else { return };
        self.names(&[name]);
        self.b.answering(name, answer, entry);
    }

    /// The slot that keeps a local across a cut, starting at its type's
    /// empty value, which no line reads: a parameter is set before any
    /// line runs, and a `let` before any line after it.
    fn kept_slot(&mut self, name: &str, local: usize, ty: &'p Ty) -> Option<SlotId> {
        let mut code = Code::new(self.program, self.meter);
        let written = self.empty_value(ty).map(|empty| code.constant(empty, ty));
        let done = self.finished(code, written, Leaves::Value(ty));
        let id = self.ty(ty).ok()?;
        let label = format!("{name}.{local}");
        self.meter.charge(label.len());
        self.names(&[label.as_str()]);
        let (strings, meter) = (&self.strings, self.meter);
        let slot = self.b.slot(&label, id, |e| done.replay(e, strings, meter));
        self.slots.push(slot);
        Some(slot)
    }

    /// One action of a body: how it starts, then `rest`, the blocks of
    /// lines it runs, innermost last, then the answer. The entry's
    /// receives the send's `parameters`.
    fn server_action(&mut self, body: &mut Body<'p>, start: Start, rest: Vec<&'p [Step]>, parameters: &'p [FieldDecl]) -> Option<ActionId> {
        let mut code = Code::new(self.program, self.meter);
        let written = self.server_lines(&mut code, body, start, rest);
        let done = self.finished(code, written, Leaves::Nothing);
        let params = self.field_types(parameters.iter().map(|field| (field.name.text.as_str(), &field.ty))).ok()?; // unmetered: `field_types` walks it through the meter
        let label = match start {
            Start::Entry => body.name.to_string(),
            Start::Then(k) => format!("{}.{k}", body.name),
        };
        self.meter.charge(label.len());
        let mut names: Vec<&str> = vec![label.as_str()];
        names.extend(self.m().each(&params).map(|(name, _)| *name));
        self.names(&names);
        self.shape_row_made();
        let (strings, meter) = (&self.strings, self.meter);
        Some(self.b.action(&label, &params, &body.writes, |e| done.replay(e, strings, meter)))
    }

    /// An action's lines: a local for each of the steps' locals, those in
    /// reach set as `start` says, then the lines.
    fn server_lines(&mut self, code: &mut Code<'p>, body: &mut Body<'p>, start: Start, rest: Vec<&'p [Step]>) -> Gen {
        let decl = body.decl;
        let mut frame = Vec::new();
        for _ in self.m().each(0..decl.locals.len()) {
            frame.push(self.within(code.local())?);
        }
        let in_reach: Vec<usize> = match start {
            Start::Entry => self.m().each(0..decl.parameters).collect(),
            Start::Then(k) => match decl.awaited.get(k) {
                Some(waits) => self.m().each(&waits.scope).copied().collect(),
                None => return Err(self.fault("a `then` of a `let` the steps do not hold")),
            },
        };
        for local in self.m().each(in_reach) {
            let (Some(ty), Some(&at)) = (decl.locals.get(local), frame.get(local)) else {
                return Err(self.fault("a local the steps do not hold"));
            };
            match start {
                Start::Entry => {
                    let index = u16::try_from(local).map_err(|_| self.fault("a parameter past the plan's count"))?;
                    code.of(Instr::Param(index), ty);
                    self.kept(code, body, local, at, ty);
                }
                Start::Then(_) => {
                    match body.awaited.get(local).copied().flatten() {
                        // The answer has landed: its mutation holds it.
                        Some(k) => {
                            let Some(mutation) = body.mutations.get(k).copied().flatten() else {
                                return Err(self.fault("a `let` that waits with no mutation"));
                            };
                            let of = decl.awaited.get(k).and_then(|waits| self.program.externs.get(waits.ext.0)).map_or(words::REST, |source| source.name.text.as_str());
                            let held = self.answer_held(ty, of);
                            code.of_held(Instr::Mutation(mutation), &held, Holds::Answer(of));
                            code.i(Instr::Unwrap);
                        }
                        None => {
                            let Some(slot) = body.slots.get(local).copied().flatten() else {
                                return Err(self.fault("a local kept in no slot"));
                            };
                            code.of(Instr::Slot(slot), ty);
                        }
                    }
                    code.i(Instr::SetLocal(at));
                }
            }
        }
        let cx = Cx { at: At::Root, component: None, frame: Some(frame), params: Vec::new(), held: Vec::new(), file: decl.file };
        self.walk(code, &cx, body, rest)
    }

    /// The value on the stack set into the local `at`, and kept in its
    /// slot when it has one.
    fn kept(&mut self, code: &mut Code<'p>, body: &Body<'p>, local: usize, at: u16, ty: &Ty) {
        code.i(Instr::SetLocal(at));
        if let Some(slot) = body.slots.get(local).copied().flatten() {
            code.i(Instr::Local(at));
            code.of(Instr::StoreSlot(slot), ty);
        }
    }

    /// The blocks of `rest`, innermost last, each from where it stands to
    /// its end, then the answer: the lines one path of an action runs.
    /// A `let` that waits ends the action, and an `if` that holds one
    /// runs each branch on to the end of the steps, as a `match` that
    /// holds one runs each case.
    fn walk(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, body: &mut Body<'p>, mut rest: Vec<&'p [Step]>) -> Gen {
        while let Some(block) = rest.pop() {
            for (at, step) in self.m().each(block.iter().enumerate()) {
                let after = block.get(at.saturating_add(1)..).unwrap_or_default();
                match step {
                    Step::SendInto { span, mutation, .. }
                        if body.decl.awaited.get(*mutation).is_some_and(|waits| waits.media_asset.is_some()) =>
                    {
                        self.resolved_media_step(code, cx, body, *span, *mutation)?;
                    }
                    Step::SendInto { .. } => {
                        let k = self.awaits(code, cx, body, step)?;
                        if !body.seen.get(k).copied().unwrap_or(true) {
                            if let Some(mark) = body.seen.get_mut(k) {
                                *mark = true;
                            }
                            let mut then = rest.clone();
                            self.meter.charge(then.len());
                            then.push(after);
                            body.pending.push((k, then));
                        }
                        return Ok(());
                    }
                    Step::If { span, condition, then, otherwise }
                        if cuts_runtime(then, &body.decl.awaited)
                            || otherwise.as_deref().is_some_and(|other| cuts_runtime(other, &body.decl.awaited)) =>
                    {
                        self.at = (cx.file, *span);
                        self.line = Some((cx.file, *span));
                        let other = code.label();
                        let end = code.label();
                        self.expr_as(code, cx, condition, &Ty::Boolean)?;
                        code.jump_if_false(other);
                        let mut yes = rest.clone();
                        self.meter.charge(yes.len());
                        yes.push(after);
                        yes.push(then);
                        self.deeper()?;
                        let written = self.walk(code, cx, body, yes);
                        self.shallower();
                        written?;
                        code.jump(end);
                        code.place(other);
                        let mut no = rest.clone();
                        self.meter.charge(no.len());
                        no.push(after);
                        no.push(otherwise.as_deref().unwrap_or_default());
                        self.deeper()?;
                        let written = self.walk(code, cx, body, no);
                        self.shallower();
                        written?;
                        code.place(end);
                        return Ok(());
                    }
                    // unmetered: `cuts_runtime` walks each line once, charged as it was checked
                    Step::Match { span, subject, cases }
                        if cases.iter().any(|case| cuts_runtime(&case.steps, &body.decl.awaited)) =>
                    {
                        self.at = (cx.file, *span);
                        self.line = Some((cx.file, *span));
                        let patterns: Vec<&'p Pattern> = self.m().each(cases).map(|case| &case.pattern).collect();
                        self.dispatch(code, cx, subject, &patterns, |emit, code, index, _, bound_locals| {
                            let Some(case) = cases.get(index) else {
                                return Err(emit.fault("a case of a `match` past its cases"));
                            };
                            for ((local, ty), &blocal) in emit.m().each(case.bindings.iter().zip(bound_locals)) {
                                let Some(at) = cx.frame.as_ref().and_then(|frame| frame.get(*local)).copied() else {
                                    return Err(emit.fault("a pattern binder the steps do not hold"));
                                };
                                code.i(Instr::Local(blocal));
                                emit.kept(code, body, *local, at, ty);
                            }
                            let mut one = rest.clone();
                            emit.meter.charge(one.len());
                            one.push(after);
                            one.push(&case.steps);
                            emit.deeper()?;
                            let written = emit.walk(code, cx, body, one);
                            emit.shallower();
                            written
                        })?;
                        return Ok(());
                    }
                    _ => self.in_place(code, cx, body, step)?,
                }
            }
        }
        let Some(answer) = &body.decl.answer else { return Ok(()) };
        let Some(ty) = body.answer else {
            return Err(self.fault("an answer of a send with no answer type"));
        };
        self.at = (cx.file, answer.span);
        self.line = Some((cx.file, answer.span));
        let depth = code.depth();
        self.expr_as(code, cx, answer, ty)?;
        code.of(Instr::Answer, ty);
        self.settled(code, depth)
    }

    /// A line written where it stands: a `let` worked out in place, an
    /// `if` or a `match` that holds no `let` that waits, or a send.
    fn in_place(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, body: &mut Body<'p>, step: &'p Step) -> Gen {
        let depth = code.depth();
        match step {
            Step::Let { span, local, value, ty } => {
                self.at = (cx.file, *span);
                self.line = Some((cx.file, *span));
                let Some(at) = cx.frame.as_ref().and_then(|frame| frame.get(*local)).copied() else {
                    return Err(self.fault("a `let` the steps do not hold"));
                };
                self.expr_as(code, cx, value, ty)?;
                self.kept(code, body, *local, at, ty);
            }
            Step::If { span, condition, then, otherwise } => {
                self.at = (cx.file, *span);
                self.line = Some((cx.file, *span));
                let other = code.label();
                let end = code.label();
                self.expr_as(code, cx, condition, &Ty::Boolean)?;
                code.jump_if_false(other);
                self.deeper()?;
                let written = self.each_in_place(code, cx, body, then);
                self.shallower();
                written?;
                code.jump(end);
                code.place(other);
                self.deeper()?;
                let written = self.each_in_place(code, cx, body, otherwise.as_deref().unwrap_or_default());
                self.shallower();
                written?;
                code.place(end);
            }
            Step::Match { span, subject, cases } => {
                self.at = (cx.file, *span);
                self.line = Some((cx.file, *span));
                let patterns: Vec<&'p Pattern> = self.m().each(cases).map(|case| &case.pattern).collect();
                self.dispatch(code, cx, subject, &patterns, |emit, code, index, _, bound_locals| {
                    let Some(case) = cases.get(index) else {
                        return Err(emit.fault("a case of a `match` past its cases"));
                    };
                    for ((local, ty), &blocal) in emit.m().each(case.bindings.iter().zip(bound_locals)) {
                        let Some(at) = cx.frame.as_ref().and_then(|frame| frame.get(*local)).copied() else {
                            return Err(emit.fault("a pattern binder the steps do not hold"));
                        };
                        code.i(Instr::Local(blocal));
                        emit.kept(code, body, *local, at, ty);
                    }
                    emit.deeper()?;
                    let written = emit.each_in_place(code, cx, body, &case.steps);
                    emit.shallower();
                    written
                })?;
            }
            Step::SendInto { span, mutation, .. }
                if body.decl.awaited.get(*mutation).is_some_and(|waits| waits.media_asset.is_some()) =>
            {
                self.resolved_media_step(code, cx, body, *span, *mutation)?;
            }
            Step::Send { .. } => self.steps(code, cx, std::slice::from_ref(step))?,
            _ => return Err(self.fault("a line steps do not hold")),
        }
        self.settled(code, depth)
    }

    /// Emits a publish-time resolved media step in place as a constant value
    /// stored in its local and kept slot, with no server call or mutation.
    fn resolved_media_step(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, body: &Body<'p>, span: crate::syntax::Span, mutation: usize) -> Gen {
        self.at = (cx.file, span);
        self.line = Some((cx.file, span));
        let Some(waits) = body.decl.awaited.get(mutation) else {
            return Err(self.fault("a media step the steps do not hold"));
        };
        let Some(asset) = &waits.media_asset else {
            return Err(self.fault("a media step with no resolved asset"));
        };
        let Some(at) = cx.frame.as_ref().and_then(|frame| frame.get(waits.local)).copied() else {
            return Err(self.fault("a media `let` the steps do not hold"));
        };
        let depth = code.depth();
        match asset {
            crate::media::MediaAsset::Constant(val) => {
                let value = self.media_constant(val, &waits.ty)?;
                code.constant(value, &waits.ty);
            }
            crate::media::MediaAsset::Table { selectors, cases } => {
                self.emit_media_table(code, cx, selectors, cases, &waits.ty)?;
            }
        }
        self.kept(code, body, waits.local, at, &waits.ty);
        self.settled(code, depth)
    }

    fn each_in_place(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, body: &mut Body<'p>, lines: &'p [Step]) -> Gen {
        for step in self.m().each(lines) {
            self.in_place(code, cx, body, step)?;
        }
        Ok(())
    }

    /// `let name = call(…)` of a send with an answer type: the send into
    /// the `let`'s mutation, as [`Emit::steps`] writes a send into a
    /// mutation of the root. Gives which `let` it is.
    fn awaits(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, body: &Body<'p>, step: &'p Step) -> Result<usize, Stop> {
        let Step::SendInto { span, mutation: k, ext, arguments } = step else {
            return Err(self.fault("a `let` that waits that is not a send"));
        };
        self.at = (cx.file, *span);
        self.line = Some((cx.file, *span));
        let program = self.program;
        let Some(declared) = program.externs.get(ext.0) else {
            return Err(self.fault("a send the program does not declare"));
        };
        let Some(mutation) = body.mutations.get(*k).copied().flatten() else {
            return Err(self.fault("a `let` that waits with no mutation"));
        };
        let depth = code.depth();
        let Stated { values, types, shapes } = self.stated(&declared.parameters, &declared.handed, arguments)?;
        self.within(Code::count(types.len()))?;
        self.push_values(code, cx, values, &types)?;
        let row = self.extern_for(Named::Extern, ext.0, &shapes)?;
        let name = declared.name.text.as_str();
        self.at = (cx.file, *span);
        code.send_into(row, name, mutation, Mode::Newest, &types);
        self.settled(code, depth)?;
        // What the `let` waits for, held as an answer where it is asked.
        if let Some(waits) = body.decl.awaited.get(*k) {
            let _ = self.answer_held(&waits.ty, name);
        }
        Ok(*k)
    }

    /// Each test that starts with `call`, against the server program's
    /// rows: the call, then each step as a person's test's step of the same
    /// words is compiled.
    fn call_tests(&mut self) -> Vec<CompiledTest> {
        let program = self.program;
        if self.meter.out() || self.stopped() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for test in self.m().each(&program.call_tests) {
            if let Ok(test) = self.call_test(test) {
                out.push(test);
            }
        }
        out
    }

    fn call_test(&mut self, test: &'p CallTestDecl) -> Result<CompiledTest, Stop> {
        let program = self.program;
        self.at = (test.file, test.span);
        let Some(decl) = program.steps.get(test.call) else {
            return Err(self.fault("a test that calls steps the program does not hold"));
        };
        let (send, parameters): (&'p str, &'p [FieldDecl]) = match decl.of {
            StepsOf::Extern(ext) => program.externs.get(ext.0).map(|declared| (declared.name.text.as_str(), declared.parameters.as_slice())),
            StepsOf::Send(sent) => program.sends.get(sent.0).map(|declared| (declared.name.text.as_str(), declared.parameters.as_slice())),
        }
        .ok_or_else(|| self.fault("a test that calls a send the program does not declare"))?;
        let mut fields: Vec<Value> = Vec::new();
        let mut size: u32 = 0;
        for (value, parameter) in self.m().each(test.fields.iter().zip(parameters)) {
            let value = self.written_out(value, &parameter.ty)?;
            size = size.saturating_add(value.size().unwrap_or(u32::MAX));
            fields.push(value);
        }
        if size > primer_plan::limits::MAX_EVENT_SIZE {
            let message = format!("the values this `call` gives come to {size} parts, and one call is given at most {}", primer_plan::limits::MAX_EVENT_SIZE);
            return Err(self.too_large(ids::LIMIT_PLAN, &message));
        }
        let mut now: i64 = 0;
        let mut given = std::collections::BTreeMap::new();
        let mut steps = Vec::new();
        let mut refused = false;
        for step in self.m().each(&test.steps) {
            self.at = (test.file, step.span);
            match self.act(&step.does, &mut now, &mut given).and_then(|act| self.admitted(&act).map(|()| act)) {
                Ok(act) => steps.push(TestStep { span: step.span, act, timing: step.timing }),
                Err(Stop) => refused = true,
            }
        }
        if refused {
            return Err(Stop);
        }
        let file = format!("{}{}", program.files.get(test.file.0).map_or("", |file| file.path.as_str()), crate::words::SOURCE_EXTENSION);
        self.meter.charge(test.name.text.len().saturating_add(send.len()).saturating_add(file.len()));
        Ok(CompiledTest {
            name: test.name.text.clone(),
            file,
            span: test.span,
            times: Vec::new(),
            connection: None,
            answers: Vec::new(),
            steps,
            kind: TestKind::Call { send: send.to_string(), fields, at: test.called },
            devices: Vec::new(),
            unnamed: false,
            settings: crate::checked::TestSettings::default(),
            duration_ms: None,
            hearing_needs: Vec::new(),
            task_needs: Vec::new(),
            action_needs: Vec::new(),
        })
    }
}
