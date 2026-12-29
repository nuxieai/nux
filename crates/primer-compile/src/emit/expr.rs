//! Expressions and an action's lines, as code.
//!
//! Each form is one arm of [`Emit::expr`] or [`Emit::step`]. Where a value
//! of one type stands for another (a `T` for a `T?`), it is turned into
//! the other where it stands ([`Emit::convert`]). What the checker lets a
//! program read but the plan cannot (a template showing a boolean, state
//! read where no record is yet) is refused where it is written.

use primer_plan::{Builtin, FactRef, Instr, RouterOp, Value};

use primer_plan::limits::MAX_VALUE_DEPTH;

use super::code::{Code, flatten};
use super::typing::{self, Held, Holds, Untyped};
use super::known::{Asked, Host};
use std::rc::Rc;

use super::{At, Cx, Deferred, Emit, Gen, Named, Stated, Stop};
use crate::check::types::{bare, held, join, optional, read_value};
use crate::checked::{Argument, Call, Change, EntryField, ExprKind, Expr, Field, Key, Part, Pattern, Read, Request, RouterCall, Step, To, Ty};
use crate::limits::MAX_EMIT_DEPTH;
use crate::refusals as ids;
use crate::syntax::Operator;
use crate::words;

impl<'p> Emit<'p> {
    /// One level deeper, within [`MAX_EMIT_DEPTH`] and, while a task's
    /// waiting condition is written, the level it gains
    /// ([`crate::limits::WAITING_LEVEL`]).
    pub(super) fn deeper(&mut self) -> Result<(), Stop> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_EMIT_DEPTH.saturating_add(self.waiting_level) {
            let message = format!(
                "this value is worked out through more than {MAX_EMIT_DEPTH} levels of expressions, functions, derives and actions that read each other, and {MAX_EMIT_DEPTH} is the most"
            );
            return Err(self.too_large(ids::LIMIT_READ_DEPTH, &message));
        }
        if !self.meter.charge(1) {
            return Err(Stop);
        }
        Ok(())
    }

    pub(super) fn shallower(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    /// The value of `expr`, as a value of type `want`.
    pub(super) fn expr_as(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, expr: &'p Expr, want: &Ty) -> Gen {
        let depth = code.depth();
        self.expr(code, cx, expr)?;
        self.convert(code, &expr.ty, want)?;
        self.at = (cx.file, expr.span);
        self.gives(code, depth, want)
    }

    /// The value of `expr`, of its own type.
    pub(super) fn expr(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, expr: &'p Expr) -> Gen {
        self.meter.note_span(cx.file.0, expr.span);
        if self.hoisting == 0 && self.views_name {
            return self.hoisted(code, cx, expr);
        }
        self.deeper()?;
        self.at = (cx.file, expr.span);
        let depth = code.depth();
        let result = self.expr_kind(code, cx, expr);
        self.shallower();
        result?;
        self.at = (cx.file, expr.span);
        self.gives(code, depth, &expr.ty)
    }

    /// `expr`, the outermost expression being written, in a program whose
    /// view gives case names: first, what each view `match` whose case
    /// name it reads matched, each worked out once into a local of the
    /// code ([`Self::hoist`]), and in reach until `expr` is written. Worked
    /// out at its start, each is set on every path through `expr` before
    /// any read of it. What `expr` reads is found in one walk of it, and
    /// nothing inside it is walked again.
    fn hoisted(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, expr: &'p Expr) -> Gen {
        let reach = self.in_reach.len();
        self.hoisting = self.hoisting.saturating_add(1);
        self.at = (cx.file, expr.span);
        let mut read = Vec::new();
        self.view_reads(expr, &mut read);
        let mut group_locals: std::collections::BTreeMap<usize, u16> = std::collections::BTreeMap::new();
        let mut result = Ok(());
        for id in read { // unmetered: each found and charged by `view_reads`
            result = self.hoist(code, cx, id, &mut group_locals);
            if result.is_err() {
                break;
            }
        }
        let result = result.and_then(|()| self.expr(code, cx, expr));
        self.hoisting = self.hoisting.saturating_sub(1);
        self.in_reach.truncate(reach);
        result
    }

    /// What the view `match` / `if case` whose case name is read by `id`
    /// matched, worked out into a local of the code and put in reach, unless
    /// it is in reach already: first each one its own value reads, the
    /// `match`es around it, so the outermost is worked out first. Multiple
    /// tagged-enum payload binders in the same `subject_group` share one
    /// evaluated subject local so the subject is evaluated strictly once.
    fn hoist(
        &mut self,
        code: &mut Code<'p>,
        cx: &Cx<'p>,
        id: usize,
        group_locals: &mut std::collections::BTreeMap<usize, u16>,
    ) -> Gen {
        if self.matched_local(id).is_some() {
            return Ok(());
        }
        let Some(subject) = self.subject_of(id) else {
            return Err(self.fault("a view's case name whose `match` the view does not hold"));
        };
        let extract = self.program.matched_extract.get(id).and_then(Option::as_ref);
        self.deeper()?;
        let mut read = Vec::new();
        self.view_reads(subject, &mut read);
        let mut result = Ok(());
        for outer in read { // unmetered: each found and charged by `view_reads`
            result = self.hoist(code, cx, outer, group_locals);
            if result.is_err() {
                break;
            }
        }
        let result = result.and_then(|()| match extract {
            None => {
                let local = self.within(code.local())?;
                self.expr(code, cx, subject)?;
                code.i(Instr::SetLocal(local));
                self.in_reach.push((id, local, matches!(subject.ty, Ty::Optional(_))));
                Ok(())
            }
            Some(crate::checked::MatchedExtract { enum_id, from, subject_group, .. }) => {
                let subj_local = match group_locals.get(subject_group).copied() {
                    Some(existing) => existing,
                    None => {
                        let local = self.within(code.local())?;
                        self.expr(code, cx, subject)?;
                        code.i(Instr::SetLocal(local));
                        group_locals.insert(*subject_group, local);
                        local
                    }
                };
                let field_local = self.within(code.local())?;
                match from.as_slice() {
                    [] => return Err(self.fault("tagged-enum view binder with no source variant")),
                    [(variant, field_idx)] => {
                        code.narrow_local(subj_local, *enum_id, *variant);
                        code.variant_field(subj_local, *field_idx);
                        code.clear_narrow_local(subj_local);
                        code.i(Instr::SetLocal(field_local));
                    }
                    many => {
                        let done = code.label();
                        let last = many.len().saturating_sub(1);
                        for (i, &(variant, field_idx)) in self.m().each(many.iter().enumerate()) {
                            if i < last {
                                let try_next = code.label();
                                let Some(vname) = self
                                    .program
                                    .tagged_enums
                                    .get(enum_id.0)
                                    .and_then(|info| info.variants.get(variant))
                                    .map(|v| v.name.text.as_str())
                                else {
                                    return Err(self.fault("a tagged-enum variant past its variants"));
                                };
                                code.i(Instr::Local(subj_local));
                                code.i(Instr::Field(0));
                                code.text(vname);
                                code.i(Instr::Equal);
                                code.jump_if_false(try_next);
                                code.narrow_local(subj_local, *enum_id, variant);
                                code.variant_field(subj_local, field_idx);
                                code.clear_narrow_local(subj_local);
                                code.i(Instr::SetLocal(field_local));
                                code.jump(done);
                                code.place(try_next);
                            } else {
                                code.narrow_local(subj_local, *enum_id, variant);
                                code.variant_field(subj_local, field_idx);
                                code.clear_narrow_local(subj_local);
                                code.i(Instr::SetLocal(field_local));
                            }
                        }
                        code.place(done);
                    }
                }
                self.in_reach.push((id, field_local, false));
                Ok(())
            }
        });
        self.shallower();
        result
    }

    /// Each id of a view's case name `expr` reads that is not in reach, in
    /// the order first read, added to `found`: one walk of `expr`, a unit
    /// a node.
    fn view_reads(&self, expr: &Expr, found: &mut Vec<usize>) {
        let mut left = vec![expr];
        while let Some(next) = left.pop() { // unmetered: each node is pushed once and charged here
            self.meter.charge(1);
            if let ExprKind::Read(Read::Matched(id)) = &next.kind
                && self.subject_of(*id).is_some()
                && self.matched_local(*id).is_none()
                && !found.contains(id)
            {
                found.push(*id);
            }
            next.each_part(&mut |part| left.push(part));
        }
    }

    /// What the view `match` whose case name is read by `id` matched
    /// ([`crate::checked::matched_subject`]).
    fn subject_of(&self, id: usize) -> Option<&'p Expr> {
        self.program.matched_subject(id)
    }

    /// The local that holds what the `match` whose case name is read by
    /// `id` matched, and whether it is an option, when it is in reach.
    fn matched_local(&self, id: usize) -> Option<(u16, bool)> {
        self.in_reach.iter().rev().find(|(of, ..)| *of == id).map(|(_, local, option)| (*local, *option)) // unmetered: one for each case name in reach, at most one for each `match` around the code
    }

    /// The one place the plan's type of a value written is held to the
    /// checker's: the code written since the stack was `depth` deep left
    /// one value more, of the type `ty`, as the machine works it out
    /// ([`super::typing`]). An instruction the machine would not take is
    /// refused where it is written; a type that is not the checker's is
    /// the emitter's mistake.
    pub(super) fn gives(&mut self, code: &mut Code<'p>, depth: Option<usize>, ty: &Ty) -> Gen {
        if let Some(untyped) = code.untyped() {
            return Err(self.untyped(untyped));
        }
        let one_more = depth.map(|depth| depth.saturating_add(1));
        if one_more.is_none() || code.depth() != one_more || code.top() != Some(ty) {
            let message = format!("the plan's code here gives a {:?} where the checker gave a {ty:?}", code.top());
            return Err(self.fault(&message));
        }
        Ok(())
    }

    /// The code written since the stack was `depth` deep left it so, and
    /// every instruction in it is one the machine takes: what a line of an
    /// action leaves.
    pub(super) fn settled(&mut self, code: &mut Code<'p>, depth: Option<usize>) -> Gen {
        if let Some(untyped) = code.untyped() {
            return Err(self.untyped(untyped));
        }
        if depth.is_none() || code.depth() != depth {
            return Err(self.fault("a line of an action that leaves values on the stack"));
        }
        Ok(())
    }

    /// An instruction the machine would not take, refused where it is
    /// written: the plan has no instruction for it (`plan.no_instruction`),
    /// or the emitter wrote it by mistake.
    pub(super) fn untyped(&mut self, untyped: Untyped) -> Stop {
        match untyped {
            Untyped::NoInstruction { instr, takes, given } => {
                let shown: Vec<String> = self
                    .m()
                    .each(&given)
                    .map(|ty| {
                        let shown = self.show(ty);
                        format!("{} `{shown}`", crate::check::article(&shown))
                    })
                    .collect();
                let message = format!(
                    "`{instr}` takes {takes}, and this gives it {}",
                    shown.join(" and ") // unmetered: two types at most, each charged as it is shown
                );
                self.refuse_here(ids::PLAN_NO_INSTRUCTION, message, ids::PLAN_NO_INSTRUCTION.remedy())
            }
            Untyped::PerRun { kind, what, observed, most } => {
                // Where the action being written says it: an action run on
                // a line is blamed on that line, not on its own lines.
                if let Some(line) = self.line {
                    self.at = line;
                }
                let message = format!(
                    "one run of this action can make {observed} {what}, and one run makes at most {most}"
                );
                self.refuse_here(kind, message, kind.remedy())
            }
            Untyped::Time { combined: true } => {
                let message = format!(
                    "a length of time from `{}` grows as time passes, so it is compared with a fixed length of time, or has a fixed one added or taken away, and this combines it otherwise",
                    words::SINCE
                );
                self.refuse_here(ids::SINCE_COMBINED, message, ids::SINCE_COMBINED.remedy())
            }
            Untyped::Time { combined: false } => {
                let message = format!(
                    "a length of time from `{}` grows as time passes, and this is read again as it does, so it is compared with a fixed length of time, not kept as it is now",
                    words::SINCE
                );
                self.refuse_here(ids::SINCE_STALE, message, ids::SINCE_STALE.remedy())
            }
            Untyped::TooDeep { levels, holds } => self.too_deep(levels, holds),
            Untyped::Fault(message) => self.fault(&message),
        }
    }

    /// A value `levels` deep, past the machine's bound, refused where it is
    /// written (`limit.type_nesting`), and, where the machine holds it one
    /// level deeper than its type, saying which place adds the level
    /// ([`Held`]). The checker held every type to the bound, so a value
    /// past it here is one of those places. One place is refused once: a
    /// second refusal of it, word for word, is not made again where the
    /// same answer or the same call is read or made a second time.
    pub(super) fn too_deep(&mut self, levels: u32, holds: Option<Held>) -> Stop {
        let most = MAX_VALUE_DEPTH;
        let message = match holds {
            None => format!("this type is {levels} levels deep, and a value is at most {most} levels deep"),
            Some(Held::Handed(to)) => format!(
                "this type is {levels} levels deep where it is handed to `{to}`, and a value is at most {most} levels deep; what a call is handed is held as one value, which is 1 of them"
            ),
            Some(Held::Answer(of)) => format!(
                "this type is {levels} levels deep as the answer of `{of}`, and a value is at most {most} levels deep; an answer is held as an `{}` until it comes, which is 1 of them",
                words::OPTION
            ),
            Some(Held::Resource(name)) => format!(
                "this type is {levels} levels deep as `{name}`, and a value is at most {most} levels deep; a `{}` is held as an `{}` until it is ready, which is 1 of them",
                words::RESOURCE,
                words::OPTION
            ),
        };
        let kind = ids::LIMIT_TYPE_NESTING;
        if self.m().each(&self.refusals).any(|refused| refused.kind.id == kind.id && refused.message == message) {
            return Stop;
        }
        self.refuse_here(kind, message, kind.remedy())
    }

    /// The type the machine holds an answer of type `answer` as until it
    /// comes, `of`'s ([`held`]): the one rule a read's, a mutation's and a
    /// send's steps' answer row and the instruction that reads each are
    /// written by. The answer inside its `some` is held to the machine's
    /// bound here, where its row is made, so an answer never read as a
    /// value is counted too; past it is refused where the emitter is
    /// writing ([`Self::too_deep`]), and the type is given all the same,
    /// so the row is still made and nothing after it faults for its lack.
    pub(super) fn answer_held(&mut self, answer: &Ty, of: &str) -> Ty {
        let held = held(answer);
        if let Err(Untyped::TooDeep { levels, .. }) = typing::measured(self.program, &held) {
            let _ = self.too_deep(levels, Some(Holds::Answer(of).kept()));
        }
        held
    }

    fn expr_kind(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, expr: &'p Expr) -> Gen {
        match &expr.kind {
            ExprKind::Number(number) => code.i(Instr::Number(*number)),
            ExprKind::Boolean(value) => code.i(Instr::Bool(*value)),
            ExprKind::Text(text) => code.text(text.as_str()),
            ExprKind::None => code.of(Instr::None, &expr.ty),
            ExprKind::Duration(duration) => code.i(Instr::Duration(super::types::millis(duration))),
            ExprKind::Template(parts) => self.template(code, cx, parts)?,
            ExprKind::List(items) => {
                let Ty::List(element) = &expr.ty else {
                    return Err(self.fault("a list whose type is not a list"));
                };
                if items.len() > primer_plan::limits::MAX_STACK
                    && let Some(fixed) = self.fixed(expr, &expr.ty)?
                    && fixed.measure().is_some()
                {
                    code.constant(fixed, &expr.ty);
                } else {
                    let count = self.within(Code::count(items.len()))?;
                    for item in self.m().each(items) {
                        self.expr_as(code, cx, item, element)?;
                    }
                    code.of(Instr::List(count), &expr.ty);
                }
            }
            ExprKind::Read(read) => self.read(code, cx, read, &expr.ty)?,
            ExprKind::Field { of, field } => self.field(code, cx, of, field, &expr.ty)?,
            ExprKind::Index { of, index } => self.index(code, cx, of, index, &expr.ty)?,
            ExprKind::Unwrap(inner) => {
                self.expr(code, cx, inner)?;
                code.i(Instr::Unwrap);
            }
            ExprKind::Call(call) => self.call(code, cx, call, &expr.ty)?,
            ExprKind::Not(inner) => {
                self.expr(code, cx, inner)?;
                code.i(Instr::Not);
            }
            ExprKind::Negative(inner) => {
                self.expr(code, cx, inner)?;
                code.i(Instr::Negate);
            }
            ExprKind::IsVariant { value, of, variant } => {
                let Some(vname) = self
                    .program
                    .tagged_enums
                    .get(of.0)
                    .and_then(|info| info.variants.get(*variant))
                    .map(|v| v.name.text.as_str())
                else {
                    return Err(self.fault("an `is` test on a variant past its enum"));
                };
                self.expr(code, cx, value)?;
                code.i(Instr::Field(0));
                code.text(vname);
                code.i(Instr::Equal);
            }
            ExprKind::Binary { operator, left, right } => self.binary(code, cx, *operator, left, right)?,
            ExprKind::If { condition, then, otherwise } => {
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, condition)?;
                code.jump_if_false(other);
                self.expr_as(code, cx, then, &expr.ty)?;
                code.jump(end);
                code.place(other);
                self.expr_as(code, cx, otherwise, &expr.ty)?;
                code.place(end);
            }
            ExprKind::Match { value, cases } => self.matching(code, cx, value, cases, &expr.ty)?,
            ExprKind::Given { value, equal } => {
                self.expr(code, cx, value)?;
                self.is_none(code, *equal)?;
            }
            ExprKind::As(inner) => self.expr_as(code, cx, inner, &expr.ty)?,
            ExprKind::Refused => return Err(self.fault("a refused value in a checked program")),
        }
        Ok(())
    }

    /// A template: its parts joined. The plan joins text with text; a
    /// number is made text first by the machine's `number_text`, the one
    /// rule for writing a number. Any other value is refused
    /// (`template.not_text`).
    fn template(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, parts: &'p [Part]) -> Gen {
        let mut first = true;
        for part in self.m().each(parts) {
            match part {
                Part::Text(text) => code.text(text.as_str()),
                Part::Value(value) => match bare(&value.ty) {
                    // An enum's value shows as its text.
                    Ty::Text | Ty::Enum(_) => self.expr_as(code, cx, value, &Ty::Text)?,
                    Ty::Number => {
                        self.expr_as(code, cx, value, &Ty::Number)?;
                        code.i(Instr::Call(Builtin::NumberText.number()));
                    }
                    shown => {
                        self.at = (cx.file, value.span);
                        let shown = self.show(shown);
                        let message = match bare(&value.ty) {
                            Ty::Boolean => format!(
                                "a template shows text, numbers and enum values, and this is a `{shown}`: choose the words to show for each value with `?` and `:`"
                            ),
                            _ => format!(
                                "a template shows text, numbers and enum values, and a `{shown}` is none of them: show the number it is worked out from, held in a `{}` of its own",
                                words::STATE
                            ),
                        };
                        return Err(self.refuse_here(ids::TEMPLATE_NOT_TEXT, message, ids::TEMPLATE_NOT_TEXT.remedy()));
                    }
                },
            }
            if !first {
                code.i(Instr::Concat);
            }
            first = false;
        }
        if first {
            code.text("");
        }
        Ok(())
    }

    /// A name read.
    fn read(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, read: &Read, ty: &Ty) -> Gen {
        let program = self.program;
        match read {
            Read::Parameter(index) => match (&cx.frame, cx.held.get(*index)) {
                (Some(_), Some(Some(Deferred { value, cx: outer, lets }))) => {
                    // Read among the `let`s of where it was written.
                    self.lets.push(Rc::clone(lets));
                    let result = self.expr(code, outer, value);
                    self.lets.pop();
                    result?;
                }
                (Some(locals), _) => {
                    let Some(local) = locals.get(*index) else {
                        return Err(self.fault("a value read that the code does not receive"));
                    };
                    code.i(Instr::Local(*local));
                }
                (None, _) => {
                    let Some(declared) = cx.params.get(*index).copied() else {
                        return Err(self.fault("a value read that the row does not receive"));
                    };
                    let index = u16::try_from(*index).map_err(|_| self.fault("a value received past the plan's count"))?;
                    code.of(Instr::Param(index), declared);
                }
            },
            Read::Prop(index) => match cx.at {
                At::Component(_) => {
                    if matches!(bare(ty), Ty::Action(_)) {
                        return Err(self.refuse_here(ids::PROP_OPTIONAL_ACTION, "an action prop is run on a line of its own, and is never read as a value".to_string(), ids::PROP_OPTIONAL_ACTION.remedy()));
                    }
                    let declared = cx.component.and_then(|c| program.components.get(c)).and_then(|c| c.props.get(*index));
                    let Some(declared) = declared else {
                        return Err(self.fault("a prop the component does not declare"));
                    };
                    let index = u16::try_from(*index).map_err(|_| self.fault("a prop past the plan's count"))?;
                    code.of(Instr::Prop(index), &declared.ty);
                }
                At::Root | At::Start => {
                    return Err(self.refuse_here(ids::ROOT_PROPS, "the program's root is presented by nothing, so nothing gives it props".to_string(), ids::ROOT_PROPS.remedy()));
                }
            },
            Read::State(index) => match cx.at {
                At::Root => {
                    let declared = self.root().and_then(|root| root.states.get(*index));
                    let (Some(slot), Some(declared)) = (self.slots.get(*index).copied(), declared) else {
                        return Err(self.fault("a state with no slot"));
                    };
                    code.of(Instr::Slot(slot), &declared.ty);
                }
                At::Component(_) => {
                    let declared = cx.component.and_then(|c| program.components.get(c)).and_then(|c| c.states.get(*index));
                    let Some(declared) = declared else {
                        return Err(self.fault("a state the component does not declare"));
                    };
                    let index = u16::try_from(*index).map_err(|_| self.fault("a state past the plan's count"))?;
                    code.of(Instr::Own(index), &declared.ty);
                }
                At::Start => return Err(self.start_reads_state()),
            },
            Read::Derive(index) => match cx.at {
                At::Root => {
                    let declared = self.root().and_then(|root| root.derives.get(*index));
                    let (Some(Some(derive)), Some(declared)) = (self.derives.get(*index).copied(), declared) else {
                        return Err(self.fault("a derive read before its row is made"));
                    };
                    code.derive(derive, &declared.ty, self.timed(derive));
                }
                // No record is there to hold a derive: what it works out is
                // worked out in place.
                At::Start | At::Component(_) => {
                    let component = cx.component.unwrap_or(program.root.0);
                    let Some(derive) = program.components.get(component).and_then(|c| c.derives.get(*index)) else {
                        return Err(self.fault("a derive the component does not declare"));
                    };
                    let inner = Cx { at: cx.at, component: cx.component, frame: None, params: Vec::new(), held: Vec::new(), file: cx.file };
                    self.expr_as(code, &inner, &derive.value, ty)?;
                }
            },
            // A fact the root's code reads is a derive row of its own,
            // written once ([`Emit::fact_row`]); where there is no record,
            // or in a component's own code, it is worked out in place.
            Read::Fact(fact) => {
                let Some(declared) = program.facts.get(fact.0) else {
                    return Err(self.fault("a fact the program does not declare"));
                };
                match cx.at {
                    At::Root => {
                        let derive = self.fact_row(fact.0)?;
                        code.derive(derive, &declared.ty, self.timed(derive));
                        self.convert(code, &declared.ty, ty)?;
                    }
                    At::Start | At::Component(_) => {
                        let inner = Cx { at: cx.at, component: cx.component, frame: None, params: Vec::new(), held: Vec::new(), file: declared.file };
                        self.expr_as(code, &inner, &declared.value, ty)?;
                    }
                }
            }
            Read::Resource(resource) => {
                let Some(declared) = program.resources.get(resource.0) else {
                    return Err(self.fault("a resource the program does not declare"));
                };
                self.known_here(cx)?;
                let is_app = declared.name.text == crate::library::APP.1
                    && program
                        .files
                        .get(declared.file.0)
                        .is_some_and(|file| file.shipped && file.path == crate::library::APP.0);
                if is_app {
                    code.i(Instr::AppOpen);
                    code.of(Instr::Record(1), ty);
                } else {
                    self.host_read(code, Asked::Resource(resource.0), ty)?;
                }
            }
            // An enum's value, held as its word.
            Read::Value { of, value } => {
                if !code.member(*of, *value) {
                    return Err(self.fault("an enum value past its values"));
                }
            }
            Read::AppOpen => {
                self.known_here(cx)?;
                code.i(Instr::AppOpen);
            }
            // The answer inside its `some`, `none` before any
            // ([`Emit::answer_held`]): a mutation holds a shape, so this is
            // the `T?` the checker reads it as.
            Read::Mutation(index) => {
                let mutation = self.mutation_here(cx, *index)?;
                let Some(declared) = program.components.get(program.root.0).and_then(|root| root.mutations.get(*index)) else {
                    return Err(self.fault("a mutation the root does not declare"));
                };
                let name = declared.name.text.as_str();
                let held = self.answer_held(&declared.ty, name);
                code.of_held(Instr::Mutation(mutation), &held, Holds::Answer(name));
            }
            // The answer, and before any answer the type's empty value
            // ([`read_value`]).
            // A count: the fact named by its call, which the host hands in
            // and her device counts as she tracks.
            Read::Asked(index) if program.components.get(program.root.0).and_then(|root| root.reads.get(*index)).is_some_and(|read| read.count) => {
                self.known_here(cx)?;
                let Some(declared) = program.components.get(program.root.0).and_then(|root| root.reads.get(*index)) else {
                    return Err(self.fault("a resource that asks a source the root does not declare"));
                };
                self.host_read(code, Asked::Count { read: *index }, &declared.ty)?;
                self.convert(code, &declared.ty, ty)?;
            }
            Read::Asked(index) if program.components.get(program.root.0).and_then(|root| root.reads.get(*index)).is_some_and(|read| read.media_asset.is_some()) => {
                let Some(declared) = program.components.get(program.root.0).and_then(|root| root.reads.get(*index)) else {
                    return Err(self.fault("a resource that asks a source the root does not declare"));
                };
                match &declared.media_asset {
                    Some(crate::media::MediaAsset::Constant(asset)) => {
                        let value = self.media_constant(asset, &declared.ty)?;
                        code.constant(value, &declared.ty);
                    }
                    Some(crate::media::MediaAsset::Table { .. }) => {
                        let Some(derive) = self.media_derives.get(*index).copied().flatten() else {
                            return Err(self.fault("a media asset lookup with no derive row"));
                        };
                        code.derive(derive, &declared.ty, self.timed(derive));
                    }
                    None => return Err(self.fault("a media asset read with no value")),
                }
                self.convert(code, &declared.ty, ty)?;
            }
            Read::Asked(index) => {
                let read = self.read_here(cx, *index)?;
                let Some(declared) = program.components.get(program.root.0).and_then(|root| root.reads.get(*index)) else {
                    return Err(self.fault("a resource that asks a source the root does not declare"));
                };
                let of = program.externs.get(declared.source.0).map_or(declared.name.text.as_str(), |source| source.name.text.as_str());
                let value = read_value(&declared.ty);
                let held = self.answer_held(&declared.ty, of);
                let empty = self.empty_value(&value.ty)?;
                let none = code.label();
                let end = code.label();
                code.of_held(Instr::ReadValue(read), &held, Holds::Answer(of));
                code.jump_if_none(none);
                code.jump(end);
                code.place(none);
                code.constant(empty, &value.ty);
                code.place(end);
                self.convert(code, &value.ty, ty)?;
            }
            Read::Let(index) => {
                let Some(local) = self.lets.last().and_then(|lets| lets.get(*index)).copied() else {
                    return Err(self.fault("a `let` read before it is set"));
                };
                code.i(Instr::Local(local));
            }
            Read::Matched(id) => {
                // Out of reach of no program the checker passes. The
                // checker gives a case name's id only to reads in its own
                // case: in a value, the case's value, which `dispatch`
                // writes with the id in reach; in a view, what the case
                // shows, and every view case's id has what it matched
                // ([`crate::checked::Checked::matched`]), so
                // the outermost expression that reads it works it out
                // first (`hoisted`). Only a checked tree made by hand
                // comes here.
                let Some((local, option)) = self.matched_local(*id) else {
                    return Err(self.fault("a case name read out of reach of the `match` that gives it"));
                };
                code.i(Instr::Local(local));
                if option {
                    code.i(Instr::Unwrap);
                }
            }
        }
        Ok(())
    }

    /// The plan's row for a mutation of the root, read where the root's
    /// code runs: only the root holds one.
    fn mutation_here(&mut self, cx: &Cx<'p>, index: usize) -> Result<primer_plan::MutationId, Stop> {
        match cx.at {
            At::Root => {}
            At::Start => return Err(self.start_reads_state()),
            At::Component(_) => self.known_here(cx)?,
        }
        match self.mutations.get(index).copied() {
            Some(mutation) => Ok(mutation),
            None => Err(self.fault("a mutation with no row")),
        }
    }

    /// The plan's row for a resource of the root that asks a source, read
    /// where the root's code runs: only the root holds one.
    fn read_here(&mut self, cx: &Cx<'p>, index: usize) -> Result<primer_plan::ReadId, Stop> {
        match cx.at {
            At::Root => {}
            At::Start => return Err(self.start_reads_state()),
            At::Component(_) => self.known_here(cx)?,
        }
        match self.reads.get(index).copied().flatten() {
            Some(read) => Ok(read),
            None => Err(self.fault("a resource that asks a source with no row")),
        }
    }

    /// Refuses a read of what the host answers in a component's own code,
    /// which reads only its props and its own state.
    fn known_here(&mut self, cx: &Cx<'p>) -> Gen {
        match cx.at {
            At::Component(_) => Err(self.refuse_here(
                ids::COMPONENT_READS_ROOT,
                "a component's own code reads its props and its own state; hand it what the program knows through a prop".to_string(), ids::COMPONENT_READS_ROOT.remedy(),
            )),
            At::Root | At::Start => Ok(()),
        }
    }

    /// A root slot's starting value that reads state, a mutation or a
    /// resource that asks a source, which no record holds yet: the checker
    /// refuses every such start (`state.start_not_fixed`), so this is a
    /// fault.
    fn start_reads_state(&mut self) -> Stop {
        self.fault("a slot's start that reads what only a record holds")
    }

    /// `a.b`: a field of a shape, or of an entry of the stack.
    fn field(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, of: &'p Expr, field: &'p Field, ty: &Ty) -> Gen {
        let program = self.program;
        match field {
            Field::Shape { shape, index } => {
                let field_ty = program.shapes.get(shape.0).and_then(|shape| shape.fields.get(*index)).map(|field| &field.ty);
                let Some(field_ty) = field_ty else {
                    return Err(self.fault("a field the shape does not declare"));
                };
                let index = u16::try_from(*index).map_err(|_| self.fault("a field past the plan's count"))?;
                self.expr(code, cx, of)?;
                code.i(Instr::Field(index));
                self.convert(code, field_ty, ty)?;
            }
            Field::Entry(entry) => return self.entry_field(code, cx, of, entry, ty),
        }
        Ok(())
    }

    /// `list[n]`, or `map[key]`: a key written as a value of the enum reads
    /// its field, the map's record holding its values in the text order of
    /// the enum's ([`Emit::text_order`]); any other key is tested against
    /// each value in turn, by its word.
    fn index(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, of: &'p Expr, index: &'p Expr, ty: &Ty) -> Gen {
        match bare(&of.ty) {
            Ty::List(element) => {
                self.expr(code, cx, of)?;
                self.expr_as(code, cx, index, &Ty::Number)?;
                code.i(Instr::Item);
                // The machine gives the item inside an optional of its
                // own, so an item that is itself optional comes as one
                // optional inside another, which the language reads as
                // one: it is made one. A core type is no more levels deep
                // than `MAX_VALUE_DEPTH` (the checker's
                // `limit.type_nesting`), so copying one is bounded work.
                if let Ty::Optional(_) = element.as_ref() {
                    flatten(code, element);
                }
                self.convert(code, &optional(element.as_ref().clone()), ty)?;
            }
            Ty::Map { key: Key::Enum(enumeration), value } => {
                let value: &'p Ty = value;
                let fields = self.text_order(*enumeration);
                let count = fields.len();
                if let ExprKind::Read(Read::Value { value: position, .. }) = &index.kind {
                    let field = fields.get(*position).and_then(|field| u16::try_from(*field).ok()).ok_or_else(|| self.fault("an enum value past the plan's count"))?;
                    self.expr(code, cx, of)?;
                    code.i(Instr::Field(field));
                    return self.convert(code, value, ty);
                }
                let map = self.within(code.local())?;
                let key = self.within(code.local())?;
                self.expr(code, cx, of)?;
                code.i(Instr::SetLocal(map));
                self.expr(code, cx, index)?;
                code.i(Instr::SetLocal(key));
                let end = code.label();
                let last = count.saturating_sub(1);
                for position in self.m().each(0..count) {
                    let field = fields.get(position).and_then(|field| u16::try_from(*field).ok()).ok_or_else(|| self.fault("an enum value past the plan's count"))?;
                    let next = code.label();
                    if position < last {
                        code.i(Instr::Local(key));
                        if !code.member(*enumeration, position) {
                            return Err(self.fault("an enum value past its values"));
                        }
                        code.i(Instr::Equal);
                        code.jump_if_false(next);
                    }
                    code.i(Instr::Local(map));
                    code.i(Instr::Field(field));
                    self.convert(code, value, ty)?;
                    if position < last {
                        code.jump(end);
                    }
                    code.place(next);
                }
                code.place(end);
            }
            _ => return Err(self.fault("an index of what is neither a list nor a map keyed by an enum")),
        }
        Ok(())
    }

    fn call(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, call: &'p Call, ty: &Ty) -> Gen {
        let program = self.program;
        match call {
            Call::Function { function, arguments } => {
                let Some(declared) = program.functions.get(function.0) else {
                    return Err(self.fault("a function the program does not declare"));
                };
                let body = &declared.body;
                let types: Vec<&'p Ty> = self.m().each(&declared.parameters).map(|parameter| &parameter.ty).collect();
                let values = self.by_parameter(arguments, types.len())?;
                let locals = self.into_locals(code, cx, values, &types)?;
                let inner = Cx { at: cx.at, component: cx.component, frame: Some(locals), params: Vec::new(), held: Vec::new(), file: declared.file };
                self.expr_as(code, &inner, body, ty)?;
            }
            Call::Shape { shape, spread, fields } => {
                let declared = program.shapes.get(shape.0).map(|shape| &shape.fields);
                let Some(declared) = declared else {
                    return Err(self.fault("a shape the program does not declare"));
                };
                let base_local = match spread {
                    Some(base) => {
                        let local = self.within(code.local())?;
                        self.expr(code, cx, base)?;
                        code.i(Instr::SetLocal(local));
                        Some(local)
                    }
                    None => None,
                };
                let count = self.within(Code::count(declared.len()))?;
                for (field, value) in self.m().each(declared.iter().zip(fields)) {
                    match value {
                        crate::checked::ShapeField::Explicit(expr) => {
                            self.expr_as(code, cx, expr, &field.ty)?;
                        }
                        crate::checked::ShapeField::Copied { src_shape, src_index, .. } => {
                            let Some(local) = base_local else {
                                return Err(self.fault("a copied shape field without a spread base"));
                            };
                            let Some(src_field_ty) = program
                                .shapes
                                .get(src_shape.0)
                                .and_then(|s| s.fields.get(*src_index))
                                .map(|f| &f.ty)
                            else {
                                return Err(self.fault("a copied shape field past its source shape"));
                            };
                            let idx = self.within(Code::count(*src_index))?;
                            code.i(Instr::Local(local));
                            code.i(Instr::Field(idx));
                            self.convert(code, src_field_ty, &field.ty)?;
                        }
                    }
                }
                code.of(Instr::Record(count), &Ty::Shape(*shape));
            }
            Call::TaggedVariant { of, variant, arguments } => {
                let Some(vdecl) = program
                    .tagged_enums
                    .get(of.0)
                    .and_then(|info| info.variants.get(*variant))
                else {
                    return Err(self.fault("a tagged-enum variant the program does not declare"));
                };
                let _ = self.within(Code::count(vdecl.fields.len().saturating_add(1)))?;
                code.text(vdecl.name.text.as_str());
                for (field, arg) in self.m().each(vdecl.fields.iter().zip(arguments)) {
                    self.expr_as(code, cx, arg, &field.ty)?;
                }
                code.make_variant(*of, *variant);
            }
            Call::Pending(index) => {
                let mutation = self.mutation_here(cx, *index)?;
                code.i(Instr::MutationPending(mutation));
            }
            Call::Failed(index) => {
                let mutation = self.mutation_here(cx, *index)?;
                code.i(Instr::MutationFailed(mutation));
            }
            Call::Failure(index) => {
                let mutation = self.mutation_here(cx, *index)?;
                let failure = match ty {
                    Ty::Optional(inner) => inner.as_ref(),
                    other => other,
                };
                let failure = self.ty(failure)?;
                code.of(Instr::MutationFailure { mutation, ty: failure }, ty);
            }
            Call::ReadPending(index) => {
                if self.is_media_asset_read(*index) {
                    code.constant(Value::Bool(false), &Ty::Boolean);
                } else {
                    let read = self.read_here(cx, *index)?;
                    code.i(Instr::ReadPending(read));
                }
            }
            Call::ReadFailed(index) => {
                if self.is_media_asset_read(*index) {
                    code.constant(Value::Bool(false), &Ty::Boolean);
                } else {
                    let read = self.read_here(cx, *index)?;
                    code.i(Instr::ReadFailed(read));
                }
            }
            Call::Current(index) => {
                if self.is_media_asset_read(*index) {
                    code.constant(Value::Bool(true), &Ty::Boolean);
                } else {
                    let read = self.read_here(cx, *index)?;
                    code.i(Instr::ReadCurrent(read));
                }
            }
            Call::ReadFailure(index) => {
                if self.is_media_asset_read(*index) {
                    code.constant(Value::None, ty);
                } else {
                    let read = self.read_here(cx, *index)?;
                    let failure = match ty {
                        Ty::Optional(inner) => inner.as_ref(),
                        other => other,
                    };
                    let failure = self.ty(failure)?;
                    code.of(Instr::ReadFailure { read, ty: failure }, ty);
                }
            }
            Call::Since(of) => self.since(code, cx, of)?,
            Call::Valid { shape, of } => {
                self.expr(code, cx, of)?;
                let ty = self.shape_type(*shape)?;
                code.i(Instr::Valid(ty));
            }
            Call::Problem { shape, field, of } => {
                self.expr(code, cx, of)?;
                let field = self.ruled_field(*shape, *field)?;
                code.i(Instr::Problem(field));
            }
            Call::Router(call) => self.router_call(code, cx, call)?,
            Call::Env(field) => code.i(Instr::Env(*field)),
            Call::HasSlot(_) => code.constant(Value::Bool(false), ty),
            Call::BuiltinLength(list) => {
                self.expr(code, cx, list)?;
                code.i(Instr::Call(Builtin::Length.number()));
            }
            Call::BuiltinAbs(num) => {
                self.expr(code, cx, num)?;
                code.i(Instr::Call(Builtin::Abs.number()));
            }
            Call::BuiltinParseDigits { text, width } => {
                self.expr(code, cx, text)?;
                self.expr(code, cx, width)?;
                code.i(Instr::Call(Builtin::ParseDigits.number()));
            }
            Call::BuiltinParseInt(text) => {
                self.expr(code, cx, text)?;
                code.i(Instr::Call(Builtin::ParseInt.number()));
            }
            Call::BuiltinParseNumber(text) => {
                self.expr(code, cx, text)?;
                code.i(Instr::Call(Builtin::ParseNumber.number()));
            }
            Call::BuiltinMap { list, item_id, body } => {
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_map(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr(code, cx, body);
                self.in_reach.pop();
                result?;
                code.end_map(head, local);
            }
            Call::BuiltinFilter { list, item_id, body } => {
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_filter(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr(code, cx, body);
                self.in_reach.pop();
                result?;
                code.end_filter(head, local, &list.ty);
            }
            Call::BuiltinFind { list, item_id, body } => {
                let Ty::List(element) = bare(&list.ty) else {
                    return Err(self.fault("`find` over a value that is not a list"));
                };
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_filter(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr_as(code, cx, body, &Ty::Boolean);
                self.in_reach.pop();
                result?;
                code.end_filter(head, local, &list.ty);
                code.i(Instr::Number(0.0));
                code.i(Instr::Item);
                if let Ty::Optional(_) = element.as_ref() {
                    flatten(code, element);
                }
                self.convert(code, &optional(element.as_ref().clone()), ty)?;
            }
            Call::BuiltinAny { list, item_id, body } => {
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_filter(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr_as(code, cx, body, &Ty::Boolean);
                self.in_reach.pop();
                result?;
                code.end_filter(head, local, &list.ty);
                code.i(Instr::Call(Builtin::Length.number()));
                code.i(Instr::Number(0.0));
                code.i(Instr::Greater);
            }
            Call::BuiltinAll { list, item_id, body } => {
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_filter(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr_as(code, cx, body, &Ty::Boolean);
                self.in_reach.pop();
                result?;
                code.i(Instr::Not);
                code.end_filter(head, local, &list.ty);
                code.i(Instr::Call(Builtin::Length.number()));
                code.i(Instr::Number(0.0));
                code.i(Instr::Equal);
            }
            Call::BuiltinCount { list, item_id, body } => {
                self.expr(code, cx, list)?;
                let local = self.within(code.local())?;
                let head = self.within(code.start_filter(local))?;
                self.in_reach.push((*item_id, local, false));
                let result = self.expr_as(code, cx, body, &Ty::Boolean);
                self.in_reach.pop();
                result?;
                code.end_filter(head, local, &list.ty);
                code.i(Instr::Call(Builtin::Length.number()));
            }
            Call::BuiltinContains { list, value } => {
                let Ty::List(element) = bare(&list.ty) else {
                    return Err(self.fault("`contains` over a value that is not a list"));
                };
                self.expr(code, cx, list)?;
                let val_local = self.within(code.local())?;
                self.expr_as(code, cx, value, element)?;
                code.i(Instr::SetLocal(val_local));
                let item_local = self.within(code.local())?;
                let head = self.within(code.start_filter(item_local))?;
                code.i(Instr::Local(item_local));
                code.i(Instr::Local(val_local));
                code.i(Instr::Equal);
                code.end_filter(head, item_local, &list.ty);
                code.i(Instr::Call(Builtin::Length.number()));
                code.i(Instr::Number(0.0));
                code.i(Instr::Greater);
            }
            Call::BuiltinRemove { list, value } => {
                let Ty::List(element) = bare(&list.ty) else {
                    return Err(self.fault("`remove` over a value that is not a list"));
                };
                self.expr(code, cx, list)?;
                let val_local = self.within(code.local())?;
                self.expr_as(code, cx, value, element)?;
                code.i(Instr::SetLocal(val_local));
                let item_local = self.within(code.local())?;
                let head = self.within(code.start_filter(item_local))?;
                code.i(Instr::Local(item_local));
                code.i(Instr::Local(val_local));
                code.i(Instr::NotEqual);
                code.end_filter(head, item_local, &list.ty);
            }
            Call::BuiltinAppend { list, value } => {
                let Ty::List(element) = bare(&list.ty) else {
                    return Err(self.fault("`append` over a value that is not a list"));
                };
                self.expr(code, cx, list)?;
                self.expr_as(code, cx, value, element)?;
                code.i(Instr::Call(Builtin::Append.number()));
            }
            Call::BuiltinToggle { list, value } => {
                let Ty::List(element) = bare(&list.ty) else {
                    return Err(self.fault("`toggle` over a value that is not a list"));
                };
                let list_local = self.within(code.local())?;
                let val_local = self.within(code.local())?;
                self.expr(code, cx, list)?;
                code.i(Instr::SetLocal(list_local));
                self.expr_as(code, cx, value, element)?;
                code.i(Instr::SetLocal(val_local));
                // Check whether `list_local` contains `val_local`.
                code.i(Instr::Local(list_local));
                let contains_item = self.within(code.local())?;
                let contains_head = self.within(code.start_filter(contains_item))?;
                code.i(Instr::Local(contains_item));
                code.i(Instr::Local(val_local));
                code.i(Instr::Equal);
                code.end_filter(contains_head, contains_item, &list.ty);
                code.i(Instr::Call(Builtin::Length.number()));
                code.i(Instr::Number(0.0));
                code.i(Instr::Greater);
                let to_append = code.label();
                let to_end = code.label();
                code.jump_if_false(to_append);
                // Present: remove all equal copies.
                code.i(Instr::Local(list_local));
                let remove_item = self.within(code.local())?;
                let remove_head = self.within(code.start_filter(remove_item))?;
                code.i(Instr::Local(remove_item));
                code.i(Instr::Local(val_local));
                code.i(Instr::NotEqual);
                code.end_filter(remove_head, remove_item, &list.ty);
                code.jump(to_end);
                // Absent: append `val_local` at the end.
                code.place(to_append);
                code.i(Instr::Local(list_local));
                code.i(Instr::Local(val_local));
                code.i(Instr::Call(Builtin::Append.number()));
                code.place(to_end);
            }
            Call::BuiltinRound { .. } | Call::BuiltinSum { .. } | Call::BuiltinSortBy { .. } => {
                return Err(self.fault("operation-only builtin reached client plan emitter"));
            }
        }
        Ok(())
    }

    /// One of the router's functions: `top` and `depth` read the router
    /// they are handed; a change takes it, and the place made by `path`,
    /// and gives the changed router. The root's router's start is the
    /// builder's.
    fn router_call(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, call: &'p RouterCall) -> Gen {
        match call {
            RouterCall::New => return Err(self.fault("the router's start written outside its slot")),
            RouterCall::Path { route, values } => {
                let Some(id) = self.stack_route_of(*route) else {
                    return Err(self.fault("a route of the router with no row in the plan"));
                };
                let count = self.within(Code::count(values.len()))?;
                for value in self.m().each(values) {
                    self.expr_as(code, cx, value, &Ty::Text)?;
                }
                code.of(Instr::Router(RouterOp::Path { route: id, count }), &Ty::Place);
            }
            RouterCall::Change { change: Change::Open, router, place } => {
                // `open` puts up the route's whole chain, so the run counts
                // that many pages presented; a location handed in may be
                // any route's, so the longest chain of them.
                let router_decl = self.root().and_then(|root| root.router.as_ref());
                let chain = match place.as_deref().map(|place| &place.kind) {
                    Some(ExprKind::Call(Call::Router(RouterCall::Path { route, .. }))) => router_decl.map_or(1, |router| router.chain(*route)),
                    Some(_) => router_decl.map_or(1, |router| self.m().each(0..router.routes.len()).map(|route| router.chain(route)).max().unwrap_or(1)),
                    None => return Err(self.fault("`open` handed no place")),
                };
                self.expr(code, cx, router)?;
                if let Some(place) = place {
                    self.expr(code, cx, place)?;
                }
                code.router_open(chain);
            }
            RouterCall::Change { change, router, place } => {
                self.expr(code, cx, router)?;
                if let Some(place) = place {
                    self.expr(code, cx, place)?;
                }
                code.i(Instr::Router(change.op()));
            }
            RouterCall::Top { router } => {
                self.expr(code, cx, router)?;
                code.i(Instr::Router(RouterOp::Top));
            }
            RouterCall::Depth { router } => {
                self.expr(code, cx, router)?;
                code.i(Instr::Router(RouterOp::Depth));
            }
            RouterCall::Query { entry, name } => {
                self.expr(code, cx, entry)?;
                self.names(&[name.as_str()]);
                let Some(name) = self.strings.borrow().known.get(name.as_str()).copied() else {
                    return Err(self.fault("a query's name not in the string pool"));
                };
                code.i(Instr::Router(RouterOp::Query(name)));
            }
        }
        Ok(())
    }

    /// A field of an entry, `of`: its `id` and its route's name, and a
    /// parameter of its `params`, which is the entry itself as the plan
    /// holds it, read for its parameters. A parameter at different
    /// positions in the routes the entry may be is read by the route it
    /// is.
    fn entry_field(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, of: &'p Expr, entry: &'p EntryField, ty: &Ty) -> Gen {
        let (op, field_ty) = match entry {
            EntryField::Params => {
                // The entry, read as its `params`.
                self.expr(code, cx, of)?;
                code.retype(ty);
                return Ok(());
            }
            EntryField::Id => (RouterOp::EntryId, Ty::Number),
            EntryField::Name => (RouterOp::EntryRoute, Ty::Text),
            EntryField::Presented => (RouterOp::EntryPresented, Ty::Boolean),
            EntryField::Param { at, .. } => match at.as_slice() {
                [(_, position), rest @ ..] if rest.iter().all(|(_, other)| other == position) => (RouterOp::EntryParam(*position), Ty::Text), // unmetered: at most a route each
                _ => return self.param_by_route(code, cx, of, at, ty),
            },
        };
        self.expr(code, cx, of)?;
        code.of(Instr::Router(op), &field_ty);
        self.convert(code, &field_ty, ty)?;
        Ok(())
    }

    /// A parameter whose position differs among the routes the entry may
    /// be: the entry is worked out once and kept in a local, its route
    /// read and kept in another, compared with each route in turn, and the
    /// parameter read at that route's position, the last taken without a
    /// test.
    fn param_by_route(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, of: &'p Expr, at: &'p [(usize, u16)], ty: &Ty) -> Gen {
        if matches!(of.ty, Ty::Optional(_)) {
            return Err(self.fault("a parameter read from an entry that may be none"));
        }
        let entry = self.within(code.local())?;
        let route = self.within(code.local())?;
        self.expr(code, cx, of)?;
        code.i(Instr::SetLocal(entry));
        code.i(Instr::Local(entry));
        code.of(Instr::Router(RouterOp::EntryRoute), &Ty::Text);
        code.i(Instr::SetLocal(route));
        let found = code.label();
        let program = self.program;
        let names: Vec<&'p str> = program
            .components
            .iter() // unmetered: stops at the root
            .find_map(|component| component.router.as_ref())
            .map(|router| self.m().each(&router.routes).map(|route| route.name.text.as_str()).collect())
            .unwrap_or_default();
        for (index, (route_at, position)) in self.m().each(at.iter().enumerate()) {
            let next = if index.saturating_add(1) < at.len() {
                let Some(name) = names.get(*route_at).copied() else {
                    return Err(self.fault("a route of the router with no name"));
                };
                let next = code.label();
                code.i(Instr::Local(route));
                code.text(name);
                code.i(Instr::Equal);
                code.jump_if_false(next);
                Some(next)
            } else {
                None
            };
            code.i(Instr::Local(entry));
            code.of(Instr::Router(RouterOp::EntryParam(*position)), &Ty::Text);
            if let Some(next) = next {
                code.jump(found);
                code.place(next);
            }
        }
        code.place(found);
        self.convert(code, &Ty::Text, ty)?;
        Ok(())
    }

    /// `since(x)`: of a moment, `Since`, which takes the moment and gives
    /// the time from it to the event; of a `moment?`, the same where the
    /// moment is, and `none` where it is not; of a fact, `SinceFact`, which
    /// reads the moment the record or the host keeps for it.
    fn since(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, of: &'p Expr) -> Gen {
        self.known_here(cx)?;
        match &of.ty {
            Ty::Moment => {
                self.expr(code, cx, of)?;
                code.i(Instr::Since);
            }
            Ty::Optional(inner) if **inner == Ty::Moment => {
                self.expr(code, cx, of)?;
                let none = code.label();
                let end = code.label();
                code.jump_if_none(none);
                code.i(Instr::Since);
                code.i(Instr::Some);
                code.jump(end);
                code.place(none);
                code.of(Instr::None, &optional(Ty::Duration));
                code.place(end);
            }
            Ty::Boolean => {
                let fact = match &of.kind {
                    ExprKind::Read(read) => match read {
                        Read::AppOpen => FactRef::AppOpen,
                        Read::Resource(resource) => match self.host(&Asked::Resource(resource.0), &Ty::Boolean)? {
                            Host::Fact(fact) => FactRef::Host(fact),
                            Host::Resource(_) => return Err(self.fault("`since` of a resource the client sets")),
                        },
                        Read::Fact(fact) => match cx.at {
                            At::Root => FactRef::Derive(self.fact_row(fact.0)?),
                            // The checker refuses `since` in a slot's start
                            // (`state.start_not_fixed`).
                            At::Start => return Err(self.fault("`since` of a fact in a slot's start")),
                            At::Component(_) => return Err(self.fault("`since` read in a component's own code")),
                        },
                        // The checker takes a boolean only of a fact; a
                        // case name names what an option holds, never one.
                        Read::Matched(_)
                        | Read::Prop(_)
                        | Read::State(_)
                        | Read::Derive(_)
                        | Read::Parameter(_)
                        | Read::Value { .. }
                        | Read::Mutation(_)
                        | Read::Asked(_)
                        | Read::Let(_) => return Err(self.fault("`since` of a boolean that is not a fact")),
                    },
                    _ => return Err(self.fault("`since` of a boolean that is not a fact")),
                };
                code.i(Instr::SinceFact(fact));
            }
            _ => return Err(self.fault("`since` of what is neither a moment nor a fact")),
        }
        Ok(())
    }

    /// What a call hands each of its `count` declared values, in their
    /// order: the argument written for it, or nothing.
    pub(super) fn by_parameter<'x>(&mut self, arguments: &'x [Argument], count: usize) -> Result<Vec<Option<&'x Expr>>, Stop> {
        let mut values: Vec<Option<&Expr>> = Vec::new();
        for _ in self.m().each(0..count) {
            values.push(None);
        }
        for argument in self.m().each(arguments) {
            let To::Parameter(index) = &argument.to;
            if let Some(slot) = values.get_mut(*index) {
                *slot = Some(&argument.value);
            }
        }
        Ok(values)
    }

    /// Each value on the stack in order, as its type: what is left out is
    /// `none`.
    pub(super) fn push_values(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, values: Vec<Option<&'p Expr>>, types: &[&'p Ty]) -> Gen {
        for (value, ty) in self.m().each(values.into_iter().zip(types)) {
            match value {
                Some(value) => self.expr_as(code, cx, value, ty)?,
                None => code.of(Instr::None, ty),
            }
        }
        Ok(())
    }

    /// Each value worked out into a local of its own, for code worked out
    /// in place that reads them (a function's body, another action's
    /// lines). Gives the locals, in the order of the values.
    fn into_locals(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, values: Vec<Option<&'p Expr>>, types: &[&'p Ty]) -> Result<Vec<u16>, Stop> {
        let mut locals = Vec::new();
        for (value, ty) in self.m().each(values.into_iter().zip(types)) {
            // A location is not kept: the code reads it where it is
            // written ([`Cx::held`]).
            if **ty == Ty::Place && value.is_some() {
                locals.push(u16::MAX);
                continue;
            }
            let local = self.within(code.local())?;
            match value {
                Some(value) => self.expr_as(code, cx, value, ty)?,
                None => code.of(Instr::None, ty),
            }
            code.i(Instr::SetLocal(local));
            locals.push(local);
        }
        Ok(locals)
    }

    fn binary(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, operator: Operator, left: &'p Expr, right: &'p Expr) -> Gen {
        match operator {
            Operator::And | Operator::Or => {
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, left)?;
                code.jump_if_false(other);
                if operator == Operator::And {
                    self.expr(code, cx, right)?;
                } else {
                    code.i(Instr::Bool(true));
                }
                code.jump(end);
                code.place(other);
                if operator == Operator::And {
                    code.i(Instr::Bool(false));
                } else {
                    self.expr(code, cx, right)?;
                }
                code.place(end);
            }
            // What the machine does not compare, asked whether it is given,
            // is the checker's [`ExprKind::Given`].
            Operator::Equal | Operator::NotEqual => {
                let Some(both) = join(&left.ty, &right.ty) else {
                    return Err(self.fault("a comparison of two types that do not agree"));
                };
                self.expr_as(code, cx, left, &both)?;
                self.expr_as(code, cx, right, &both)?;
                code.i(if operator == Operator::Equal { Instr::Equal } else { Instr::NotEqual });
            }
            // The checker refuses `??` (`option.fallback`).
            Operator::Otherwise => return Err(self.fault("a `??` the checker passed")),
            Operator::Less
            | Operator::AtMost
            | Operator::Greater
            | Operator::AtLeast
            | Operator::Add
            | Operator::Subtract
            | Operator::Multiply
            | Operator::Divide
            | Operator::Remainder => {
                let instr = match operator {
                    Operator::Less => Instr::Less,
                    Operator::AtMost => Instr::LessOrEqual,
                    Operator::Greater => Instr::Greater,
                    Operator::AtLeast => Instr::GreaterOrEqual,
                    Operator::Add => Instr::Add,
                    Operator::Subtract => Instr::Subtract,
                    Operator::Multiply => Instr::Multiply,
                    Operator::Divide => Instr::Divide,
                    Operator::Remainder => Instr::Remainder,
                    Operator::And | Operator::Or | Operator::Equal | Operator::NotEqual | Operator::Otherwise => {
                        return Err(self.fault("an operator written above taken as arithmetic"));
                    }
                };
                // Two values of one enum are ordered by their text: each
                // turned to its rank in text order, worked out here.
                if let (Ty::Enum(of), Ty::Enum(other)) = (&left.ty, &right.ty) {
                    if of != other {
                        return Err(self.fault("an ordering of two enums the checker did not make one"));
                    }
                    let ranks = self.ranks(*of);
                    for side in [left, right] { // unmetered: two sides
                        self.expr(code, cx, side)?;
                        self.by_value(code, *of, |emit, code, index| match ranks.get(index) {
                            Some(&rank) => {
                                code.i(Instr::Number(rank));
                                Ok(())
                            }
                            None => Err(emit.fault("an enum value past its ranks")),
                        })?;
                    }
                    code.i(instr);
                    return Ok(());
                }
                self.expr(code, cx, left)?;
                self.expr(code, cx, right)?;
                code.i(instr);
            }
        }
        Ok(())
    }

    /// The one presence test: the optional on top of the stack taken, and
    /// whether it is `none` left in its place (`equal`), or whether it is
    /// given. Every [`ExprKind::Given`] and [`Pattern::NotGiven`] the
    /// checker decided is written so: the machine compares none of them.
    pub(super) fn is_none(&mut self, code: &mut Code<'p>, equal: bool) -> Gen {
        let kept = self.within(code.local())?;
        let none = code.label();
        let end = code.label();
        code.jump_if_none(none);
        code.i(Instr::SetLocal(kept));
        code.i(Instr::Bool(!equal));
        code.jump(end);
        code.place(none);
        code.i(Instr::Bool(equal));
        code.place(end);
        Ok(())
    }

    /// A `match`: the value held in a local, then each case tested in
    /// order, the first that holds taken. The last case, and an `else`,
    /// are taken without a test: the checker has seen every value has a
    /// case.
    fn matching(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, value: &'p Expr, cases: &'p [crate::checked::Case], ty: &Ty) -> Gen {
        let patterns: Vec<&'p Pattern> = self.m().each(cases).map(|case| &case.pattern).collect();
        let option = matches!(value.ty, Ty::Optional(_));
        self.dispatch(code, cx, value, &patterns, |emit, code, index, local, bound_locals| match cases.get(index) {
            Some(case) => {
                let reach = emit.in_reach.len();
                if let Some(id) = case.declares {
                    emit.in_reach.push((id, local, option));
                }
                for ((mid, _), &blocal) in emit.m().each(case.bindings.iter().zip(bound_locals)) {
                    emit.in_reach.push((*mid, blocal, false));
                }
                let written = emit.expr_as(code, cx, &case.value, ty);
                emit.in_reach.truncate(reach);
                written
            }
            None => Err(emit.fault("a case of a `match` past its cases")),
        })
    }

    /// The one way a `match` chooses its case, for one that gives a value
    /// and one that chooses the lines that run: `subject` worked out once
    /// and held in a local, then each pattern tested in order, and
    /// `write` handed the position of the first that holds, the subject local,
    /// and any extracted tagged-enum payload locals in canonical arm binder order.
    pub(super) fn dispatch(
        &mut self,
        code: &mut Code<'p>,
        cx: &Cx<'p>,
        subject: &'p Expr,
        patterns: &[&'p Pattern],
        mut write: impl FnMut(&mut Self, &mut Code<'p>, usize, u16, &[u16]) -> Gen,
    ) -> Gen {
        let local = self.within(code.local())?;
        self.expr(code, cx, subject)?;
        code.i(Instr::SetLocal(local));
        let end = code.label();
        let last = patterns.len().saturating_sub(1);
        for (index, pattern) in self.m().each(patterns.iter().enumerate()) {
            let untested = index == last || matches!(pattern, Pattern::Else);
            let next = code.label();
            let mut bound_locals: Vec<u16> = Vec::new();
            if let Pattern::TaggedVariant { of, alts } = pattern {
                match alts.as_slice() {
                    [] => {
                        code.jump(next);
                        code.place(next);
                        continue;
                    }
                    [only] => {
                        if !untested {
                            let Some(vname) = self
                                .program
                                .tagged_enums
                                .get(of.0)
                                .and_then(|info| info.variants.get(only.variant))
                                .map(|v| v.name.text.as_str())
                            else {
                                return Err(self.fault("a tagged-enum variant past its variants"));
                            };
                            code.i(Instr::Local(local));
                            code.i(Instr::Field(0));
                            code.text(vname);
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                        if !only.field_indices.is_empty() {
                            code.narrow_local(local, *of, only.variant);
                            for &fidx in self.m().each(&only.field_indices) {
                                let blocal = self.within(code.local())?;
                                code.variant_field(local, fidx);
                                code.i(Instr::SetLocal(blocal));
                                bound_locals.push(blocal);
                            }
                            code.clear_narrow_local(local);
                        }
                    }
                    many => {
                        let binder_count = many.first().map_or(0, |a| a.field_indices.len());
                        for _ in self.m().each(0..binder_count) {
                            bound_locals.push(self.within(code.local())?);
                        }
                        let matched = code.label();
                        let last_alt = many.len().saturating_sub(1);
                        for (ai, alt) in self.m().each(many.iter().enumerate()) {
                            let alt_untested = untested && ai == last_alt;
                            let try_next = if ai < last_alt { code.label() } else { next };
                            if !alt_untested {
                                let Some(vname) = self
                                    .program
                                    .tagged_enums
                                    .get(of.0)
                                    .and_then(|info| info.variants.get(alt.variant))
                                    .map(|v| v.name.text.as_str())
                                else {
                                    return Err(self.fault("a tagged-enum variant past its variants"));
                                };
                                code.i(Instr::Local(local));
                                code.i(Instr::Field(0));
                                code.text(vname);
                                code.i(Instr::Equal);
                                code.jump_if_false(try_next);
                            }
                            if !alt.field_indices.is_empty() {
                                code.narrow_local(local, *of, alt.variant);
                                for (&fidx, &blocal) in self.m().each(alt.field_indices.iter().zip(&bound_locals)) {
                                    code.variant_field(local, fidx);
                                    code.i(Instr::SetLocal(blocal));
                                }
                                code.clear_narrow_local(local);
                            }
                            if ai < last_alt {
                                code.jump(matched);
                                code.place(try_next);
                            }
                        }
                        code.place(matched);
                    }
                }
            } else if !untested {
                match pattern {
                    Pattern::NotGiven => {
                        // The checker's [`Pattern::NotGiven`]: the presence test.
                        code.i(Instr::Local(local));
                        self.is_none(code, true)?;
                        code.jump_if_false(next);
                    }
                    Pattern::None => {
                        // `case none`, tested; `case some(v)` is never tested, as
                        // it is an `else`.
                        code.i(Instr::Local(local));
                        code.of(Instr::None, &subject.ty);
                        code.i(Instr::Equal);
                        code.jump_if_false(next);
                    }
                    Pattern::Enum { of, values } => match values.as_slice() {
                        [] => code.jump(next),
                        [only] => {
                            code.i(Instr::Local(local));
                            if !code.member(*of, *only) {
                                return Err(self.fault("an enum value past its values"));
                            }
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                        many => {
                            let matched = code.label();
                            for (vi, &v) in self.m().each(many.iter().enumerate()) {
                                code.i(Instr::Local(local));
                                if !code.member(*of, v) {
                                    return Err(self.fault("an enum value past its values"));
                                }
                                code.i(Instr::Equal);
                                if vi.saturating_add(1) < many.len() {
                                    let try_next = code.label();
                                    code.jump_if_false(try_next);
                                    code.jump(matched);
                                    code.place(try_next);
                                } else {
                                    code.jump_if_false(next);
                                }
                            }
                            code.place(matched);
                        }
                    },
                    Pattern::Text(values) => match values.as_slice() {
                        [] => code.jump(next),
                        [only] => {
                            code.i(Instr::Local(local));
                            code.text(only.as_str());
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                        many => {
                            let matched = code.label();
                            for (vi, v) in self.m().each(many.iter().enumerate()) {
                                code.i(Instr::Local(local));
                                code.text(v.as_str());
                                code.i(Instr::Equal);
                                if vi.saturating_add(1) < many.len() {
                                    let try_next = code.label();
                                    code.jump_if_false(try_next);
                                    code.jump(matched);
                                    code.place(try_next);
                                } else {
                                    code.jump_if_false(next);
                                }
                            }
                            code.place(matched);
                        }
                    },
                    Pattern::Number(values) => match values.as_slice() {
                        [] => code.jump(next),
                        [only] => {
                            code.i(Instr::Local(local));
                            code.i(Instr::Number(*only));
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                        many => {
                            let matched = code.label();
                            for (vi, &v) in self.m().each(many.iter().enumerate()) {
                                code.i(Instr::Local(local));
                                code.i(Instr::Number(v));
                                code.i(Instr::Equal);
                                if vi.saturating_add(1) < many.len() {
                                    let try_next = code.label();
                                    code.jump_if_false(try_next);
                                    code.jump(matched);
                                    code.place(try_next);
                                } else {
                                    code.jump_if_false(next);
                                }
                            }
                            code.place(matched);
                        }
                    },
                    Pattern::TaggedVariant { .. } | Pattern::Else => {}
                }
            }
            write(self, code, index, local, &bound_locals)?;
            if untested {
                break;
            }
            code.jump(end);
            code.place(next);
        }
        code.place(end);
        Ok(())
    }

    /// An action's lines, in order. Each line of the action being
    /// written, not of one it runs in place, is kept as the line to blame
    /// for what one run of it makes ([`Untyped::PerRun`]).
    pub(super) fn steps(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, steps: &'p [Step]) -> Gen {
        let outer = self.line;
        let result = self.each_step(code, cx, steps);
        self.line = outer;
        result
    }

    fn each_step(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, steps: &'p [Step]) -> Gen {
        for step in self.m().each(steps) {
            if self.inlined == 0 {
                self.line = Some((cx.file, step_span(step)));
            }
            self.deeper()?;
            let depth = code.depth();
            let result = self.step(code, cx, step);
            self.shallower();
            result?;
            self.settled(code, depth)?;
        }
        Ok(())
    }

    fn step(&mut self, code: &mut Code<'p>, cx: &Cx<'p>, step: &'p Step) -> Gen {
        let program = self.program;
        match step {
            Step::Assign { span, state, value } => {
                self.at = (cx.file, *span);
                let component = cx.component.and_then(|component| program.components.get(component));
                let Some(declared) = component.and_then(|component| component.states.get(*state)) else {
                    return Err(self.fault("a state the component does not declare"));
                };
                self.expr_as(code, cx, value, &declared.ty)?;
                match cx.at {
                    At::Root => {
                        let Some(slot) = self.slots.get(*state).copied() else {
                            return Err(self.fault("a state with no slot"));
                        };
                        code.of(Instr::StoreSlot(slot), &declared.ty);
                    }
                    At::Component(_) => {
                        let position = u16::try_from(*state).map_err(|_| self.fault("a state past the plan's count"))?;
                        code.of(Instr::StoreOwn(position), &declared.ty);
                    }
                    At::Start => return Err(self.fault("a line outside an action")),
                }
            }
            Step::If { span, condition, then, otherwise } => {
                self.at = (cx.file, *span);
                let other = code.label();
                let end = code.label();
                self.expr(code, cx, condition)?;
                code.jump_if_false(other);
                self.steps(code, cx, then)?;
                code.jump(end);
                code.place(other);
                if let Some(otherwise) = otherwise {
                    self.steps(code, cx, otherwise)?;
                }
                code.place(end);
            }
            Step::Match { span, subject, cases } => {
                self.at = (cx.file, *span);
                let patterns: Vec<&'p Pattern> = self.m().each(cases).map(|case| &case.pattern).collect();
                self.dispatch(code, cx, subject, &patterns, |emit, code, index, _, bound_locals| match cases.get(index) {
                    Some(case) => {
                        if !case.bindings.is_empty() {
                            if emit.lets.is_empty() {
                                emit.lets.push(Rc::default());
                            }
                            let meter = emit.m();
                            if let Some(lets) = emit.lets.last_mut().map(Rc::make_mut) {
                                for (&(let_local, _), &slot) in meter.each(case.bindings.iter().zip(bound_locals)) {
                                    if lets.len() <= let_local {
                                        lets.resize(let_local.saturating_add(1), slot);
                                    }
                                    if let Some(at) = lets.get_mut(let_local) {
                                        *at = slot;
                                    }
                                }
                            }
                        }
                        emit.steps(code, cx, &case.steps)
                    }
                    None => Err(emit.fault("a case of a `match` past its cases")),
                })?;
            }
            Step::Request { span, request } => {
                self.at = (cx.file, *span);
                self.request(code, cx, request)?;
            }
            Step::SendInto { span, mutation, ext, arguments } => {
                self.at = (cx.file, *span);
                let Some(declared) = program.externs.get(ext.0) else {
                    return Err(self.fault("a send the program does not declare"));
                };
                let Stated { values, types, shapes } = self.stated(&declared.parameters, &declared.handed, arguments)?;
                self.within(Code::count(types.len()))?;
                self.push_values(code, cx, values, &types)?;
                let index = *mutation;
                let mutation = self.mutation_here(cx, index)?;
                let Some(mode) = self.modes.get(index).copied() else {
                    return Err(self.fault("a mutation with no mode"));
                };
                let ext = self.extern_for(Named::Extern, ext.0, &shapes)?;
                // What the send is handed is refused, if at all, at the send.
                self.at = (cx.file, *span);
                code.send_into(ext, declared.name.text.as_str(), mutation, mode, &types);
            }
            Step::Refresh { span, read } => {
                self.at = (cx.file, *span);
                let read = self.read_here(cx, *read)?;
                code.refresh(read);
            }
            Step::Fire { span, trigger } => {
                self.at = (cx.file, *span);
                code.fire(primer_plan::ObjectId(0), trigger.as_str());
            }
            Step::Haptic { span, preset, intensity } => {
                self.at = (cx.file, *span);
                self.expr(code, cx, preset)?;
                let has_intensity = if let Some(intensity) = intensity {
                    self.expr_as(code, cx, intensity, &Ty::Number)?;
                    true
                } else {
                    false
                };
                code.haptic(has_intensity);
            }
            Step::Clear { span, mutation } => {
                self.at = (cx.file, *span);
                let index = *mutation;
                let mutation = self.mutation_here(cx, index)?;
                let Some(mode) = self.modes.get(index).copied() else {
                    return Err(self.fault("a mutation with no mode"));
                };
                code.clear_mutation(mutation, mode);
            }
            Step::Let { span, local, value, ty } => {
                self.at = (cx.file, *span);
                let slot = self.within(code.local())?;
                self.expr_as(code, cx, value, ty)?;
                code.i(Instr::SetLocal(slot));
                if self.lets.is_empty() {
                    self.lets.push(Rc::default());
                }
                if let Some(lets) = self.lets.last_mut().map(Rc::make_mut) {
                    // A `let` is set before any line reads it, in the order
                    // the action numbers them.
                    if lets.len() <= *local {
                        lets.resize(local.saturating_add(1), slot);
                    }
                    if let Some(at) = lets.get_mut(*local) {
                        *at = slot;
                    }
                }
            }
            Step::Send { span, send, arguments } => {
                self.at = (cx.file, *span);
                let Some(declared) = program.sends.get(send.0) else {
                    return Err(self.fault("a send the program does not declare"));
                };
                let Stated { values, types, shapes } = self.stated(&declared.parameters, &declared.handed, arguments)?;
                self.within(Code::count(types.len()))?;
                self.push_values(code, cx, values, &types)?;
                let send = self.extern_for(Named::Send, send.0, &shapes)?;
                self.at = (cx.file, *span);
                code.send(send, declared.name.text.as_str(), &types);
            }
            Step::Action { span, action, arguments } => {
                self.at = (cx.file, *span);
                let component = cx.component.and_then(|component| program.components.get(component));
                let Some(declared) = component.and_then(|component| component.actions.get(*action)) else {
                    return Err(self.fault("an action the component does not declare"));
                };
                let types: Vec<&'p Ty> = self.m().each(&declared.receives).map(|field| &field.ty).collect();
                let values: Vec<Option<&Expr>> = self.m().each(arguments).map(Some).collect();
                let locals = self.into_locals(code, cx, values, &types)?;
                // A location it receives is worked out where it is read.
                let held = if self.m().each(&types).any(|ty| **ty == Ty::Place) {
                    let outer = Rc::new(cx.clone());
                    let lets = self.lets.last().cloned().unwrap_or_default();
                    self.m()
                        .each(arguments.iter().zip(&types))
                        .map(|(value, ty)| (**ty == Ty::Place).then(|| Deferred { value, cx: Rc::clone(&outer), lets: Rc::clone(&lets) }))
                        .collect()
                } else {
                    Vec::new()
                };
                let inner = Cx { at: cx.at, component: cx.component, frame: Some(locals), params: Vec::new(), held, file: cx.file };
                self.inlined = self.inlined.saturating_add(1);
                // The action run has `let`s of its own.
                self.lets.push(Rc::default());
                let result = self.steps(code, &inner, &declared.steps);
                self.lets.pop();
                self.inlined = self.inlined.saturating_sub(1);
                result?;
            }
            Step::Prop { span, prop, arguments } => {
                self.at = (cx.file, *span);
                let component = cx.component.and_then(|component| program.components.get(component));
                let declared_prop = component.and_then(|component| component.props.get(*prop));
                let takes: &'p [Ty] = match declared_prop.map(|field| &field.ty) {
                    Some(Ty::Action(takes)) => takes,
                    _ => return Err(self.fault("a prop run on a line that is not an action")),
                };
                let to = declared_prop.map_or(words::REST, |field| field.name.text.as_str());
                self.within(Code::count(takes.len()))?;
                for (value, ty) in self.m().each(arguments.iter().zip(takes)) {
                    self.expr_as(code, cx, value, ty)?;
                }
                let position = u16::try_from(*prop).map_err(|_| self.fault("a prop past the plan's count"))?;
                let declared: Vec<&'p Ty> = self.m().each(takes).collect();
                self.at = (cx.file, *span);
                code.call_prop(position, to, &declared);
            }
        }
        Ok(())
    }

    /// `exit`.
    pub(super) fn request(&mut self, code: &mut Code<'p>, _cx: &Cx<'p>, request: &'p Request) -> Gen {
        match request {
            Request::Exit => code.i(Instr::Exit),
        }
        Ok(())
    }

    /// A value written where it must be fixed when the plan is made (what
    /// a route row hands an action ahead of the prop's own values), as the
    /// constant it is, of type `want`. `None` when it reads anything else.
    pub(super) fn fixed(&mut self, expr: &Expr, want: &Ty) -> Result<Option<Value>, Stop> {
        if let Some(value) = self.fixed_member(expr, want)? {
            return Ok(Some(value));
        }
        self.deeper()?;
        let result = self.fixed_kind(expr);
        self.shallower();
        match result? {
            Some(value) => Ok(Some(self.convert_value(value, &expr.ty, want)?)),
            None => Ok(None),
        }
    }

    /// An enum's value turned to text or to another enum ([`ExprKind::As`])
    /// where a constant of `want` is written: its member's word, as the
    /// plan holds it either way. `None` for any other value.
    fn fixed_member(&mut self, expr: &Expr, want: &Ty) -> Result<Option<Value>, Stop> {
        let mut inner = expr;
        let mut peeled = 0usize;
        while let ExprKind::As(within) = &inner.kind { // unmetered: at most two turns, below
            peeled = peeled.saturating_add(1);
            if peeled > 2 {
                return Ok(None);
            }
            inner = within;
        }
        let ExprKind::Read(Read::Value { of, value }) = &inner.kind else { return Ok(None) };
        let program = self.program;
        let Some(member) = program.members(*of).get(*value) else { return Ok(None) };
        let target = match want {
            Ty::Optional(within) => within.as_ref(),
            other => other,
        };
        let (made, ty) = match target {
            Ty::Text => {
                self.meter.charge(member.len());
                (Value::text(member.clone()), Ty::Text)
            }
            // One look in the wider set's index, as a widening makes
            // (`Checked::holds_value`).
            Ty::Enum(to) if to != of => {
                self.meter.charge(member.len());
                if !program.holds_value(*to, member) {
                    return Ok(None);
                }
                self.meter.charge(member.len());
                (Value::text(member.clone()), target.clone())
            }
            _ => return Ok(None),
        };
        Ok(Some(self.convert_value(made, &ty, want)?))
    }

    fn fixed_kind(&mut self, expr: &Expr) -> Result<Option<Value>, Stop> {
        let program = self.program;
        Ok(Some(match &expr.kind {
            // A turned value, as its own type ([`Self::fixed`] turns it).
            ExprKind::As(inner) => match self.fixed(inner, &expr.ty)? {
                Some(value) => value,
                None => return Ok(None),
            },
            ExprKind::Number(number) => match Value::number(*number) {
                Some(value) => value,
                None => return Ok(None),
            },
            ExprKind::Boolean(value) => Value::Bool(*value),
            ExprKind::Text(text) => {
                // A constant owns its text: the one copy, charged first.
                self.meter.charge(text.len());
                Value::text(text.clone())
            }
            ExprKind::None => Value::None,
            ExprKind::Duration(duration) => Value::Duration(super::types::millis(duration)),
            ExprKind::Read(read) => match read {
                // An enum's value, held as its word.
                Read::Value { of, value } => {
                    let Some(member) = program.members(*of).get(*value) else {
                        return Err(self.fault("an enum value past its values"));
                    };
                    self.meter.charge(member.len());
                    Value::text(member.as_str())
                }
                // Read as the code runs: a case name too, which the checker
                // never takes for written out (`not_written_out`).
                Read::Matched(_)
                | Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_) => return Ok(None),
            },
            ExprKind::Negative(inner) => match self.fixed_kind(inner)? {
                Some(Value::Number(number)) => match Value::number(-number.get()) {
                    Some(value) => value,
                    None => return Ok(None),
                },
                Some(Value::Duration(ms)) => Value::Duration(ms.saturating_neg()),
                _ => return Ok(None),
            },
            ExprKind::Template(parts) => {
                let mut text = String::new();
                for part in self.m().each(parts) {
                    match part {
                        Part::Text(part) => {
                            self.meter.charge(part.len());
                            text.push_str(part);
                        }
                        Part::Value(_) => return Ok(None),
                    }
                }
                Value::text(text)
            }
            ExprKind::List(items) => {
                let Ty::List(element) = &expr.ty else { return Ok(None) };
                let mut values = Vec::new();
                for item in self.m().each(items) {
                    match self.fixed(item, element)? {
                        Some(value) => values.push(value),
                        None => return Ok(None),
                    }
                }
                Value::List(values)
            }
            ExprKind::Call(Call::Shape { shape, spread, fields }) => {
                let Some(declared) = program.shapes.get(shape.0) else { return Ok(None) };
                let src_base = match spread {
                    Some(base) => match self.fixed(base, &base.ty)? {
                        Some(base_val) => Some(base_val),
                        None => return Ok(None),
                    },
                    None => None,
                };
                let src_values = match &src_base {
                    Some(Value::Record(values)) => Some(values.as_slice()),
                    Some(_) => return Ok(None),
                    None => None,
                };
                let mut values = Vec::new();
                for (field, value) in self.m().each(declared.fields.iter().zip(fields)) {
                    let fixed_value = match value {
                        crate::checked::ShapeField::Explicit(expr) => match self.fixed(expr, &field.ty)? {
                            Some(value) => value,
                            None => return Ok(None),
                        },
                        crate::checked::ShapeField::Copied { src_index, .. } => {
                            let Some(copied) = src_values.and_then(|src| src.get(*src_index)) else {
                                return Ok(None);
                            };
                            copied.clone()
                        }
                    };
                    values.push(fixed_value);
                }
                Value::Record(values)
            }
            ExprKind::Call(Call::TaggedVariant { of, variant, arguments }) => {
                let Some(vdecl) = program
                    .tagged_enums
                    .get(of.0)
                    .and_then(|info| info.variants.get(*variant))
                else {
                    return Ok(None);
                };
                self.meter.charge(vdecl.name.text.len());
                let mut values = Vec::with_capacity(vdecl.fields.len().saturating_add(1));
                values.push(Value::text(vdecl.name.text.as_str()));
                for (field, arg) in self.m().each(vdecl.fields.iter().zip(arguments)) {
                    match self.fixed(arg, &field.ty)? {
                        Some(val) => values.push(val),
                        None => return Ok(None),
                    }
                }
                Value::Record(values)
            }
            ExprKind::IsVariant { value, of, variant } => {
                let Some(vdecl) = program
                    .tagged_enums
                    .get(of.0)
                    .and_then(|info| info.variants.get(*variant))
                else {
                    return Ok(None);
                };
                let Some(val) = self.fixed(value, &value.ty)? else {
                    return Ok(None);
                };
                match &val {
                    Value::Record(items) => match items.first() {
                        Some(Value::Text(tag)) => Value::Bool(tag.as_str() == vdecl.name.text.as_str()),
                        _ => return Ok(None),
                    },
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        }))
    }

    /// Whether root read `index` is a publish-time media asset (constant or
    /// Level-2 finite-domain lookup table).
    pub(super) fn is_media_asset_read(&self, index: usize) -> bool {
        self.program
            .components
            .get(self.program.root.0)
            .and_then(|root| root.reads.get(index))
            .is_some_and(|read| read.media_asset.is_some())
    }

    /// Emits a Level-2 publish-time media lookup table: evaluates each finite
    /// selector once into a local, then branches over their domains to push the
    /// matching [`crate::media::MediaValue`] constant onto the stack.
    pub(super) fn emit_media_table(
        &mut self,
        code: &mut Code<'p>,
        cx: &Cx<'p>,
        selectors: &'p [crate::media::MediaSelector],
        cases: &'p [crate::media::MediaCase],
        ty: &'p Ty,
    ) -> Gen {
        let mut selector_locals = Vec::new();
        for selector in self.m().each(selectors) {
            let local = self.within(code.local())?;
            let sel_ty = selector.finite_ty().as_ty();
            match *selector {
                crate::media::MediaSelector::State { index, .. } => {
                    self.read(code, cx, &Read::State(index), &sel_ty)?;
                }
                crate::media::MediaSelector::Derive { index, .. } => {
                    self.read(code, cx, &Read::Derive(index), &sel_ty)?;
                }
                crate::media::MediaSelector::Asked { index, .. } => {
                    self.read(code, cx, &Read::Asked(index), &sel_ty)?;
                }
                crate::media::MediaSelector::Local { index, .. } => {
                    self.read(code, cx, &Read::Parameter(index), &sel_ty)?;
                }
                crate::media::MediaSelector::Here => {
                    self.read(code, cx, &Read::AppOpen, &Ty::Boolean)?;
                }
            }
            code.i(Instr::SetLocal(local));
            selector_locals.push(local);
        }
        self.emit_media_table_cases(code, selectors, &selector_locals, cases, ty)
    }

    fn emit_media_table_cases(
        &mut self,
        code: &mut Code<'p>,
        selectors: &'p [crate::media::MediaSelector],
        locals: &[u16],
        cases: &'p [crate::media::MediaCase],
        ty: &'p Ty,
    ) -> Gen {
        let Some((&first_selector, rest_selectors)) = selectors.split_first() else {
            let Some(only) = cases.first() else {
                return Err(self.fault("a media lookup table with no cases"));
            };
            let value = self.media_constant(&only.result, ty)?;
            code.constant(value, ty);
            return Ok(());
        };
        let Some((&local, rest_locals)) = locals.split_first() else {
            return Err(self.fault("a media lookup selector with no local"));
        };
        self.deeper()?;
        let written = match first_selector.finite_ty() {
            crate::media::MediaFiniteTy::Boolean => {
                let half = cases.len() / 2;
                let (on_true, on_false) = cases.split_at(half);
                let false_label = code.label();
                let end = code.label();
                code.i(Instr::Local(local));
                code.jump_if_false(false_label);
                self.emit_media_table_cases(code, rest_selectors, rest_locals, on_true, ty)?;
                code.jump(end);
                code.place(false_label);
                self.emit_media_table_cases(code, rest_selectors, rest_locals, on_false, ty)?;
                code.place(end);
                Ok(())
            }
            crate::media::MediaFiniteTy::Enum(enumeration) => {
                let count = self.program.members(enumeration).len();
                if count == 0 || cases.len() < count {
                    return Err(self.fault("a media enum lookup table does not match its enum"));
                }
                let stride = cases.len() / count;
                if count == 1 {
                    self.emit_media_table_cases(code, rest_selectors, rest_locals, cases, ty)
                } else {
                    let end = code.label();
                    let last = count.saturating_sub(1);
                    let mut result = Ok(());
                    for position in self.m().each(0..count) {
                        let start = position.saturating_mul(stride);
                        let slice = if position == last {
                            cases.get(start..).unwrap_or_default()
                        } else {
                            cases.get(start..start.saturating_add(stride)).unwrap_or_default()
                        };
                        let next = code.label();
                        if position < last {
                            code.i(Instr::Local(local));
                            if !code.member(enumeration, position) {
                                result = Err(self.fault("an enum value past its values"));
                                break;
                            }
                            code.i(Instr::Equal);
                            code.jump_if_false(next);
                        }
                        if let Err(stop) = self.emit_media_table_cases(code, rest_selectors, rest_locals, slice, ty) {
                            result = Err(stop);
                            break;
                        }
                        if position < last {
                            code.jump(end);
                        }
                        code.place(next);
                    }
                    code.place(end);
                    result
                }
            }
        };
        self.shallower();
        written
    }

    /// Converts a compile-time [`crate::media::MediaValue`] into a plan [`Value`].
    pub(super) fn media_constant(&mut self, value: &crate::media::MediaValue, ty: &Ty) -> Result<Value, Stop> {
        let _ = self.ty(ty)?;
        match value {
            crate::media::MediaValue::Text { value, .. } => Ok(Value::text(value.clone())),
            crate::media::MediaValue::Number(number) => Value::number(*number).ok_or_else(|| self.fault("a media number is not finite")),
            crate::media::MediaValue::Bool(flag) => Ok(Value::Bool(*flag)),
            crate::media::MediaValue::None => Ok(Value::None),
            crate::media::MediaValue::Some(inner) => {
                let inner_ty = match ty {
                    Ty::Optional(inner_ty) => inner_ty.as_ref(),
                    other => other,
                };
                Ok(Value::some(self.media_constant(inner, inner_ty)?))
            }
            crate::media::MediaValue::List(items) => {
                let element_ty = match ty {
                    Ty::List(element) => element.as_ref(),
                    other => other,
                };
                let mut out = Vec::new();
                for item in self.m().each(items) {
                    out.push(self.media_constant(item, element_ty)?);
                }
                Ok(Value::List(out))
            }
            crate::media::MediaValue::Enum { word, .. } => Ok(Value::text(word.clone())),
            crate::media::MediaValue::Record { shape, fields } => {
                let Some(declared) = self.program.shapes.get(shape.0) else {
                    return Err(self.fault("a media record of a shape the program does not declare"));
                };
                let mut out = Vec::new();
                for (field, val) in self.m().each(declared.fields.iter().zip(fields.iter())) {
                    out.push(self.media_constant(val, &field.ty)?);
                }
                Ok(Value::Record(out))
            }
        }
    }
}

/// Where a line is written.
fn step_span(step: &Step) -> crate::syntax::Span {
    match step {
        Step::Assign { span, .. }
        | Step::If { span, .. }
        | Step::Match { span, .. }
        | Step::Request { span, .. }
        | Step::SendInto { span, .. }
        | Step::Clear { span, .. }
        | Step::Refresh { span, .. }
        | Step::Fire { span, .. }
        | Step::Haptic { span, .. }
        | Step::Let { span, .. }
        | Step::Send { span, .. }
        | Step::Action { span, .. }
        | Step::Prop { span, .. } => *span,
    }
}
