//! The steps beneath a `send server` line (phase 6b): the work the server
//! does when the send is made.
//!
//! A body of steps is an action's body. Its lines are read by the action's
//! reader and checked here by the action's checker ([`Checker::block`]), in
//! a context of their own ([`Site::Steps`]): the send's parameters, bound by
//! name as a function's are, then the steps' own `let`s. Each line reaches
//! the action's own checks through the same function; this module holds
//! only what is new:
//!
//! - which sends take steps (`steps.place`): a `send server`, at the top of
//!   a file;
//! - what a step may not read (`steps.reach`): a `derive` or a resource
//!   about the person, `here`, `since`, a count, a
//!   request, a `send client` or `source client`, a mutation, a state or a
//!   resource asked again ([`Checker::steps_reach`], called from each place
//!   that would read it);
//! - `let name = call(…)` of a `send server` with an answer type or a
//!   `source server`, which the steps wait for ([`Checker::server_step`]);
//!   of a send with none, there is nothing to hold, and it gives no value
//!   anywhere (`steps.let`); such a call anywhere else holds its answer
//!   nowhere (`steps.unused`), as does any value on a line of its own;
//! - the last line, the answer (`steps.answer`);
//! - sends whose steps reach themselves (`steps.cycle`), and the limits of
//!   [`crate::limits`]: how deep sends with steps start one another, and
//!   how many `let`s wait across the program.
//!
//! What a body is to the Experience plan does not change: a `send server`
//! with steps is a `send server`, and nothing here reads or sets
//! `needs_server` or an action's home.

use std::rc::Rc;

use super::expr::{Callee, Found, Space};
use super::flow::{ActionWork, called};
use super::graph::{self, Edge};
use super::names::Declares;
use super::near::Said;
use super::types::{Fit, is_poison, poison};
use super::{Checker, Cx, Item, ReadAt, ReadForm, Site};
use crate::checked::{Awaited, ExternId, FileId, SendId, Step, StepsDecl, StepsOf, Ty, cuts};
use crate::limits::{MAX_STEPS_AWAITED, MAX_STEPS_DEPTH, MAX_STEPS_LINES};
use crate::refusals as ids;
use crate::syntax::{self as syn, Side, Span};
use crate::words;

/// A send with steps beneath it, as the checker holds it.
pub(super) struct Body<'a> {
    pub file: usize,
    pub of: StepsOf,
    pub syntax: &'a syn::Send,
    pub lines: &'a syn::SendBody,
    /// Its steps, once checked with nothing refused in them.
    pub checked: Option<Rc<StepsDecl>>,
}

/// A line of steps the steps' own rules decided: the step it gives, if
/// any, and the name of a `let` it brings into reach.
type ServerLine<'a> = (Option<Step>, Option<&'a str>);

/// What steps give a call written as the whole of a `let`'s value
/// ([`Checker::awaits`]).
pub(super) enum Awaits {
    /// The send with an answer type or the source at this position, whose
    /// answer the steps wait for.
    Waits(usize),
    /// Refused, as this says.
    Refused(Said),
    /// A value, which the action's checker checks.
    Not,
}

/// What [`Checker::steps_value_alone`] says of a value written on a line
/// of steps of its own, `what` named as a message puts it.
pub(super) fn steps_value_alone_said(at: Span, what: &str) -> Said {
    let message = format!(
        "{what}, and a line of steps of its own holds it nowhere: read it where it is needed, in a `{}`, an argument or a condition, or end the steps of a send with an answer type with it",
        words::LET
    );
    Said { at, kind: ids::STEPS_UNUSED, message, fix: ids::STEPS_UNUSED.remedy() }
}

/// What steps say of `what`, a name a message puts as "`exit`, which
/// changes what the person sees,", read at `at` and out of their reach.
pub(super) fn steps_reach_said(at: Span, what: &str) -> Said {
    let message = format!(
        "{what} is out of the steps' reach: steps read only the send's parameters, their own `{}`s, and the sends, sources, functions, shapes and enums in reach",
        words::LET
    );
    Said { at, kind: ids::STEPS_REACH, message, fix: ids::STEPS_REACH.remedy() }
}

impl<'a> Checker<'a> {
    /// Phase 6b: every send's steps, then the rules across them.
    pub(super) fn send_steps(&mut self) {
        self.gather_bodies();
        for index in self.meter.each(0..self.bodies.len()) {
            self.check_body(index);
        }
        self.steps_chains();
        self.steps_awaited();
        self.validate_source_media_chains();
    }

    /// Each send with lines beneath it whose steps are taken; the rest are
    /// refused (`steps.place`). A send that says nowhere it runs is refused
    /// already (`send.place`).
    fn gather_bodies(&mut self) {
        let mut found: Vec<(usize, StepsOf, &'a syn::Send, &'a syn::SendBody, Side, bool)> = Vec::new();
        for (index, info) in self.meter.each(self.externs.iter().enumerate()) {
            if let Some(lines) = &info.syntax.body {
                found.push((info.file, StepsOf::Extern(ExternId(index)), info.syntax, lines, info.place, info.source));
            }
        }
        for (index, info) in self.meter.each(self.sends.iter().enumerate()) {
            if let Some(lines) = &info.syntax.body {
                found.push((info.file, StepsOf::Send(SendId(index)), info.syntax, lines, info.place, false));
            }
        }
        for (file, of, syntax, lines, place, source) in self.meter.each(found) {
            if syntax.place.is_none() && syntax.needs.is_empty() {
                continue;
            }
            let name = syntax.name.text.as_str();
            let refused = if place != Side::Server {
                Some(format!(
                    "`{name}` runs on the client, and steps run on the server: declare `{needs} {server}` on a `{send}` with steps, or on a `{source}` whose steps make pictures from `nuxie/media`",
                    needs = words::NEEDS,
                    server = words::SERVER,
                    send = words::SEND,
                    source = words::SOURCE,
                ))
            } else if source && self.externs.get(match of { StepsOf::Extern(e) => e.0, StepsOf::Send(_) => usize::MAX }).is_some_and(|info| info.answer.is_none()) {
                Some(format!(
                    "`{name}` is a `{}` with steps and declares no answer type: write `: Type` on its line and end its steps with a value of that type",
                    words::SOURCE
                ))
            } else {
                None
            };
            match refused {
                Some(message) if place != Side::Server => self.refuse(file, lines.span, ids::STEPS_PLACE, message, ids::STEPS_PLACE.remedy()),
                Some(message) => self.refuse(file, syntax.name.span, ids::STEPS_ANSWER, message, ids::STEPS_ANSWER.remedy()),
                None => self.bodies.push(Body { file, of, syntax, lines, checked: None }),
            }
        }
    }

    /// One send's steps: its parameters bound by name, its lines, then its
    /// last line against its answer type.
    fn check_body(&mut self, index: usize) {
        let Some(body) = self.bodies.get(index) else { return };
        let (file, of, syntax, lines) = (body.file, body.of, body.syntax, body.lines);
        let (signature, answer) = match of {
            StepsOf::Extern(ext) => match self.externs.get(ext.0) {
                Some(info) => (&info.signature, info.answer.clone()),
                None => return,
            },
            StepsOf::Send(send) => match self.sends.get(send.0) {
                Some(info) => (&info.signature, None),
                None => return,
            },
        };
        let mut cx = self.cx(Site::Steps(index));
        cx.local_types = self.meter.each(signature.parameters.iter()).map(|field| field.ty.clone()).collect();
        let parameters = cx.local_types.len();
        for parameter in self.meter.each(&syntax.parameters) {
            let name = parameter.name.text.as_str();
            if let Some(&at) = signature.by_name.get(name) {
                cx.locals.entry(name).or_insert(at);
            }
        }
        let before = self.refusals.len();
        let mut work = ActionWork::new();
        let (steps, lets) = self.block(&mut cx, &lines.steps, &mut work);
        let answer = self.steps_answer(&mut cx, file, syntax, lines, answer.as_ref());
        self.leave(&mut cx, lets);
        if self.refusals.len() > before {
            return;
        }
        let mut seen = vec![false; work.awaited.len()]; // unmetered: one for each `let` that waits, charged as each was checked
        let written = self.written(&mut vec![&steps[..]], &mut seen, 0);
        if written > MAX_STEPS_LINES {
            let name = syntax.name.text.as_str();
            let message = format!(
                "`{name}`'s steps are written as more than {MAX_STEPS_LINES} lines: a `{}` that waits inside an `if` or a `{}` writes the lines after it once for each way of reaching them",
                words::LET,
                words::MATCH
            );
            self.refuse(file, syntax.name.span, ids::LIMIT_STEPS_SIZE, message, ids::LIMIT_STEPS_SIZE.remedy());
            return;
        }
        self.meter.charge(cx.local_types.len());
        let checked = StepsDecl {
            file: FileId(file),
            span: syntax.span,
            of,
            locals: cx.local_types,
            parameters,
            awaited: work.awaited,
            steps,
            answer,
        };
        if let Some(body) = self.bodies.get_mut(index) {
            body.checked = Some(Rc::new(checked));
        }
    }

    /// The last line of a send with an answer type: a value of that type.
    fn steps_answer(&mut self, cx: &mut Cx<'a>, file: usize, syntax: &'a syn::Send, lines: &'a syn::SendBody, answer: Option<&Ty>) -> Option<crate::checked::Expr> {
        let ty = answer?;
        let name = syntax.name.text.as_str();
        let Some(written) = &lines.answer else {
            if !is_poison(ty) {
                let shown = self.show(ty);
                let a = super::article(&shown);
                // A block `if` last: the answer is one value, and an `if`
                // that chooses it is a conditional value on one line.
                let (message, at) = match lines.steps.last() {
                    Some(syn::Step::If { span, .. } | syn::Step::IfCase { span, .. }) => (
                        format!(
                            "`{name}` answers {a} `{shown}`, and its last line is an `{}` block, a step: the steps end with one `{shown}`, and a choice of it is written on that line, `condition {} one {} other`",
                            words::IF,
                            words::OPTIONAL,
                            words::COLON
                        ),
                        *span,
                    ),
                    // A `match` of lines last: one that chooses the answer
                    // gives a value from each case on its own line.
                    Some(syn::Step::Match { span, .. }) => (
                        format!(
                            "`{name}` answers {a} `{shown}`, and its last line is a `{}` whose cases hold lines, a step: the steps end with one `{shown}`, and a `{}` that chooses it gives {a} `{shown}` from each case, `{case} {some}(v) {arrow} value` and `{case} {none} {arrow} value`",
                            words::MATCH,
                            words::MATCH,
                            case = words::CASE,
                            some = words::SOME,
                            none = words::NONE,
                            arrow = words::LAMBDA,
                        ),
                        *span,
                    ),
                    _ => (format!("`{name}` answers {a} `{shown}`, and its last line is a step: the steps end with the `{shown}` they answer"), lines.span),
                };
                self.refuse(file, at, ids::STEPS_ANSWER, message, ids::STEPS_ANSWER.remedy());
            }
            return None;
        };
        // A told send written last is a step the steps take before they
        // end, and not their answer; one the phone makes is out of reach.
        if let Some((callee, _)) = called(written)
            && let found @ Found::Item(Item::Send(_)) = self.find(cx, callee, Space::Value)
        {
            if let Some(said) = self.answer_said(written.span, callee, found, name, ty) {
                self.refuse(file, said.at, said.kind, said.message, said.fix);
            }
            return None;
        }
        cx.answering = Some((written.span, name, ty.clone()));
        let expected = super::expected::Expected::declared(
            super::expected::Set::Returns,
            file,
            &syntax.name,
        );
        // Bare `none` as the last line of a non-optional `send` keeps its
        // targeted `steps.answer` diagnostic rather than `type.mismatch`.
        let want = if matches!(&written.kind, syn::ExprKind::None) && !matches!(ty, Ty::Optional(_))
        {
            super::expected::Want::Hint(ty)
        } else {
            super::expected::Want::new(ty, expected)
        };
        let got = self.expr(cx, written, Some(want));
        if !is_poison(ty) && !is_poison(&got.ty) && self.fits_value(ty, &got.ty) != Fit::Yes {
            let message = format!("`{name}` answers a `{}`, and its last line is a `{}`", self.show(ty), self.show(&got.ty));
            self.refuse(file, written.span, ids::STEPS_ANSWER, message, ids::STEPS_ANSWER.remedy());
            return None;
        }
        Some(super::expr::turned(ty, got))
    }

    /// What steps that answer give `callee`, where the resolver finds
    /// `found`, called at `at` as their last line, the send `send`
    /// answering `ty`: a told send is a step, and not the answer, and one
    /// the phone makes is out of reach. The one rule, which the last line
    /// acts on and which a name spelled near an unknown callee there is
    /// weighed by ([`Checker::call_verdict`]). `None` for anything else,
    /// and where the answer's type was refused.
    pub(super) fn answer_said(&self, at: Span, callee: &str, found: Found, send: &str, ty: &Ty) -> Option<Said> {
        let Found::Item(Item::Send(_)) = found else { return None };
        if let Some(what) = self.on_the_phone(found, callee) {
            return Some(steps_reach_said(at, &what));
        }
        let shown = self.show(ty);
        (!is_poison(ty)).then(|| Said {
            at,
            kind: ids::STEPS_ANSWER,
            message: format!("`{send}` answers {} `{shown}`, and its last line, `{callee}(…)`, is a step: the steps end with the `{shown}` they answer", super::article(&shown)),
            fix: ids::STEPS_ANSWER.remedy(),
        })
    }

    /// A line of steps the steps' own rules decide, or `None` for a line
    /// the action's checker checks as it is.
    pub(super) fn server_step(&mut self, cx: &mut Cx<'a>, step: &'a syn::Step, work: &mut ActionWork) -> Option<ServerLine<'a>> {
        match step {
            syn::Step::Send { mutation, .. } => {
                let message = format!(
                    "the steps hold no mutation, so nothing lands in `{}`: write `{} {} = call(…)`, and the steps wait for the answer",
                    mutation.text,
                    words::LET,
                    mutation.text
                );
                self.refuse(cx.file(), mutation.span, ids::STEPS_REACH, message, ids::STEPS_REACH.remedy());
                Some((None, None))
            }
            syn::Step::Assign { name, .. } => {
                self.steps_reach(cx, name.span, &format!("`{}`, a state,", name.text));
                Some((None, None))
            }
            syn::Step::Refresh { read, .. } => {
                self.steps_reach(cx, read.span, &format!("`{}`, a resource,", read.text));
                Some((None, None))
            }
            syn::Step::Fire { trigger, .. } => {
                self.steps_reach(cx, trigger.span, &format!("`{}`, an animator trigger,", trigger.text));
                Some((None, None))
            }
            syn::Step::Haptic { span, .. } => {
                let message = "a `haptic` runs on the person's device and cannot appear inside a server send's steps".to_string();
                self.refuse(cx.file(), *span, ids::HAPTIC_IN_STEPS, message, ids::HAPTIC_IN_STEPS.remedy());
                Some((None, None))
            }
            syn::Step::Let { span, name, is, value, .. } => {
                let (callee, arguments) = called(value)?;
                let found = self.find(cx, callee, Space::Value);
                match self.awaits(value.span, callee, found) {
                    Awaits::Waits(declared) => {
                        let callee_span = match &value.kind {
                            syn::ExprKind::Call { name, .. } => name.span,
                            _ => value.span,
                        };
                        self.record_ref(
                            cx.file(),
                            callee_span,
                            crate::refs::SymbolId::Extern(crate::checked::ExternId(declared)),
                            crate::refs::RefKind::Call,
                            Some(callee),
                        );
                        Some(self.awaited_let(cx, *span, name, is.as_ref(), value, declared, arguments, work))
                    }
                    Awaits::Refused(said) => {
                        self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
                        Some((None, self.poisoned_let(cx, name)))
                    }
                    // Any other call is a value of the action's checker,
                    // which knows the call is what the `let` holds whole.
                    Awaits::Not => {
                        cx.awaited = Some(value.span);
                        None
                    }
                }
            }
            syn::Step::If { .. } | syn::Step::IfCase { .. } | syn::Step::Match { .. } | syn::Step::Call { .. } => None,
        }
    }

    /// What steps give a call of `callee`, where the resolver finds
    /// `found`, written at `at` as the whole of a `let`'s value: the one
    /// rule for it, which a `let` of steps acts on, and which a name spelled
    /// near an unknown callee there is weighed by ([`Checker::call_verdict`]).
    /// A send with an answer type or a source of the server is waited for;
    /// what the phone makes or answers, a count, and a send with no answer
    /// type are refused; anything else is a value, checked as one.
    pub(super) fn awaits(&self, at: Span, callee: &str, found: Found) -> Awaits {
        if let Some(what) = self.on_the_phone(found, callee) {
            return Awaits::Refused(steps_reach_said(at, &what));
        }
        match found {
            Found::Item(Item::Extern(declared)) if self.is_count(declared) => {
                Awaits::Refused(steps_reach_said(at, &format!("`{callee}`, which counts what the person did,")))
            }
            Found::Item(Item::Extern(declared)) if self.is_assigned(declared) => {
                Awaits::Refused(steps_reach_said(at, &format!("`{callee}`, which assigns an experiment version on a `{}`,", words::RESOURCE)))
            }
            Found::Item(Item::Send(_)) => Awaits::Refused(Said {
                at,
                kind: ids::STEPS_LET,
                message: format!("`{callee}` has no answer type, so a `{}` of it holds nothing: write the call on a line of its own", words::LET),
                fix: ids::STEPS_LET.remedy(),
            }),
            // A send with an answer type or a source: the steps wait for
            // its answer.
            Found::Item(Item::Extern(declared)) => Awaits::Waits(declared),
            _ => Awaits::Not,
        }
    }

    /// `let name = call(…)` of a `send server` with an answer type or a
    /// `source server`: a send into a mutation of the steps' own, the lines
    /// after it waiting for the answer, which `name` holds. A source is
    /// asked once, as a send is called: steps hold no resource to ask it
    /// again. Its arguments are bound as a send's into a mutation are, and
    /// its name is a `let`'s.
    #[allow(clippy::too_many_arguments)]
    fn awaited_let(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        name: &'a syn::Name,
        is: Option<&'a syn::Type>,
        value: &'a syn::Expr,
        declared: usize,
        arguments: &'a [syn::Argument],
        work: &mut ActionWork,
    ) -> ServerLine<'a> {
        self.not_reserved(cx.file(), name, Declares::Value);
        let given: Vec<&'a syn::Argument> = self.meter.each(arguments.iter()).collect();
        let bound = self.arguments(cx, span, Callee::Extern(declared), &given);
        if !self.let_name_free(cx, name) {
            return (None, None);
        }
        let read = ReadAt { form: ReadForm::Let, name, call: value, is };
        let ty = self.read_type(cx.file(), Site::File(cx.file()), declared, read);
        let local = cx.local_types.len();
        cx.local_types.push(ty.clone());
        cx.locals.insert(name.text.as_str(), local);
        // Every local in reach that holds a slot, by its number.
        self.meter.charge(cx.local_types.len());
        let scope = cx.slots();
        let mutation = work.awaited.len();
        work.awaited.push(Awaited { local, ext: ExternId(declared), ty, scope, media_asset: None });
        (Some(Step::SendInto { span, mutation, ext: ExternId(declared), arguments: bound.arguments }), Some(name.text.as_str()))
    }

    /// A `let` whose value was refused, in reach as what was refused, so
    /// no line that reads it is refused again.
    fn poisoned_let(&mut self, cx: &mut Cx<'a>, name: &'a syn::Name) -> Option<&'a str> {
        if cx.locals.contains_key(name.text.as_str()) {
            return None;
        }
        cx.locals.insert(name.text.as_str(), cx.local_types.len());
        cx.local_types.push(poison());
        Some(name.text.as_str())
    }

    /// Refuses what a step reads that is out of the steps' reach, `what`
    /// named as a message puts it: "`exit`, which changes what the person
    /// sees,".
    pub(super) fn steps_reach(&mut self, cx: &Cx<'a>, at: Span, what: &str) {
        let said = steps_reach_said(at, what);
        self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
    }

    /// Refuses a value written on a line of steps of its own, `what` named
    /// as a message puts it: "`email` is a value of the steps".
    pub(super) fn steps_value_alone(&mut self, cx: &Cx<'a>, at: Span, what: &str) {
        let said = steps_value_alone_said(at, what);
        self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
    }

    /// What a step names that the phone makes or answers, as a refusal
    /// puts it, or `None`: a `send client`, of either kind, or a `source
    /// client`.
    fn on_the_phone(&self, found: Found, name: &str) -> Option<String> {
        let (place, what) = match found {
            Found::Item(Item::Send(send)) => (self.sends.get(send).map(|info| info.place), format!("a `{}` with `{} {}`", words::SEND, words::NEEDS, words::CLIENT)),
            Found::Item(Item::Extern(declared)) if self.is_source(declared) => {
                (self.externs.get(declared).map(|info| info.place), format!("a `{}` with `{} {}`", words::SOURCE, words::NEEDS, words::CLIENT))
            }
            Found::Item(Item::Extern(declared)) => (self.externs.get(declared).map(|info| info.place), format!("a `{}` with `{} {}`", words::SEND, words::NEEDS, words::CLIENT)),
            _ => return None,
        };
        (place == Some(Side::Client)).then(|| format!("`{name}`, {what},"))
    }

    /// What steps refuse of a name read in them, where the resolver finds
    /// `found`, at `at`: what is out of their reach. The one rule, for a
    /// read written exactly and for a name spelled near an unknown one.
    pub(super) fn steps_read_said(&self, at: Span, name: &str, found: Found) -> Option<Said> {
        match found {
            Found::Item(Item::Fact(_)) => Some(steps_reach_said(at, &format!("`{name}`, a `{}` worked out for the person,", words::DERIVE))),
            Found::Item(Item::Resource(_)) => Some(steps_reach_said(at, &format!("`{name}`, which a host answers about the person,"))),
            _ => None,
        }
    }

    /// What steps refuse of a call written in a step's value, or on a line
    /// of its own, where the resolver finds `found`, at `at`: what the phone
    /// makes or answers is out of reach; a send with an answer type or a
    /// source is waited for only in a `let` ([`Self::awaits`]); a send with
    /// none gives no value. The one rule, as [`Self::steps_read_said`] is.
    pub(super) fn steps_call_said(&self, at: Span, name: &str, found: Found) -> Option<Said> {
        if let Some(what) = self.on_the_phone(found, name) {
            return Some(steps_reach_said(at, &what));
        }
        match found {
            Found::Item(Item::Extern(declared)) if self.is_count(declared) => Some(steps_reach_said(at, &format!("`{name}`, which counts what the person did,"))),
            Found::Item(Item::Extern(declared)) if self.is_assigned(declared) => {
                Some(steps_reach_said(at, &format!("`{name}`, which assigns an experiment version on a `{}`,", words::RESOURCE)))
            }
            Found::Item(Item::Extern(_)) => Some(Said {
                at,
                kind: ids::STEPS_UNUSED,
                message: format!(
                    "`{name}` has an answer type, and the steps wait for its answer however it is written: hold it in a `{}`, `{} answer = {name}(…)`, and read `answer`",
                    words::LET,
                    words::LET
                ),
                fix: ids::STEPS_UNUSED.remedy(),
            }),
            Found::Item(Item::Send(_)) => Some(Said {
                at,
                kind: ids::STEPS_LET,
                message: format!("`{name}` has no answer type, so it gives no value: write the call on a line of its own"),
                fix: ids::STEPS_LET.remedy(),
            }),
            _ => None,
        }
    }

    /// How many lines the steps are written as, from the lines `rest` holds
    /// (the innermost block last) to the answer, stopping once past
    /// [`MAX_STEPS_LINES`]. Each `let` that waits ends the action it is
    /// written in, and the lines after it, through the blocks around it,
    /// are its `then`'s, counted once (`seen`). An `if` that holds one is
    /// followed down each branch, each running on through the lines after
    /// the `if`, as is each case of a `match` that holds one; any other line
    /// is written in place. `emit::steps` cuts the
    /// steps the same way. Walked iteratively with a work stack so long
    /// sequences of awaited sends never deepen the call stack.
    fn written<'s>(&self, rest: &mut Vec<&'s [Step]>, seen: &mut Vec<bool>, so_far: usize) -> usize {
        let mut count = so_far;
        let mut work: Vec<Vec<&'s [Step]>> = vec![core::mem::take(rest)];
        'paths: while let Some(mut path) = work.pop() {
            if !self.meter.charge(1) || count > MAX_STEPS_LINES {
                return count;
            }
            while let Some(block) = path.pop() {
                for (at, step) in self.meter.each(block.iter().enumerate()) {
                    if count > MAX_STEPS_LINES {
                        return count;
                    }
                    count = count.saturating_add(lines_in(step));
                    match step {
                        Step::SendInto { mutation, .. } => {
                            if seen.get(*mutation).copied().unwrap_or(true) {
                                continue 'paths;
                            }
                            if let Some(mark) = seen.get_mut(*mutation) {
                                *mark = true;
                            }
                            path.push(block.get(at.saturating_add(1)..).unwrap_or_default());
                            work.push(path);
                            continue 'paths;
                        }
                        Step::If { then, otherwise, .. } if cuts(then) || otherwise.as_deref().is_some_and(cuts) => {
                            let after = block.get(at.saturating_add(1)..).unwrap_or_default();
                            let mut no = path.clone();
                            no.push(after);
                            no.push(otherwise.as_deref().unwrap_or_default());
                            let mut yes = path;
                            yes.push(after);
                            yes.push(then);
                            // LIFO: push `no` first so `yes` runs first, matching DFS order.
                            work.push(no);
                            work.push(yes);
                            continue 'paths;
                        }
                        // unmetered: `cuts` walks each line once, charged as it was checked
                        Step::Match { cases, .. } if cases.iter().any(|case| cuts(&case.steps)) => {
                            let after = block.get(at.saturating_add(1)..).unwrap_or_default();
                            for case in self.meter.each(cases.iter().rev()) {
                                let mut one = path.clone();
                                one.push(after);
                                one.push(&case.steps);
                                work.push(one);
                            }
                            continue 'paths;
                        }
                        _ => {}
                    }
                }
            }
            count = count.saturating_add(1);
        }
        count
    }

    /// The name of the send a body's steps belong to.
    fn body_name(&self, index: usize) -> &'a str {
        self.bodies.get(index).map_or("", |body| body.syntax.name.text.as_str())
    }

    /// The body of the send a step calls or makes, if it has steps.
    fn body_of(&self, of: StepsOf) -> Option<usize> {
        self.meter.each(self.bodies.iter()).position(|body| body.of == of)
    }

    /// Each send with steps that `steps` call or make, where.
    fn body_edges(&self, steps: &[Step], edges: &mut Vec<Edge>) {
        for step in self.meter.each(steps) {
            let (of, at) = match step {
                Step::SendInto { span, ext, .. } => (StepsOf::Extern(*ext), *span),
                Step::Send { span, send, .. } => (StepsOf::Send(*send), *span),
                Step::If { then, otherwise, .. } => {
                    self.body_edges(then, edges);
                    if let Some(otherwise) = otherwise {
                        self.body_edges(otherwise, edges);
                    }
                    continue;
                }
                Step::Match { cases, .. } => {
                    for case in self.meter.each(cases) {
                        self.body_edges(&case.steps, edges);
                    }
                    continue;
                }
                _ => continue,
            };
            if let Some(to) = self.body_of(of) {
                edges.push(Edge { to, at });
            }
        }
    }

    /// Sends whose steps reach themselves (`steps.cycle`), and chains of
    /// sends with steps deeper than a call may start
    /// (`limit.steps_depth`).
    fn steps_chains(&mut self) {
        let mut edges: Vec<Vec<Edge>> = Vec::new();
        for body in self.meter.each(&self.bodies) {
            let mut out = Vec::new();
            if let Some(checked) = &body.checked {
                self.body_edges(&checked.steps, &mut out);
            }
            edges.push(out);
        }
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(&walked.loops) {
            let (from_name, to_name) = (self.body_name(*from), self.body_name(edge.to));
            let message = if from_name == to_name {
                format!("`{from_name}`'s steps call `{from_name}` again, and a send's steps never reach it again")
            } else {
                format!("`{from_name}`'s steps call `{to_name}`, whose steps reach `{from_name}` again, and a send's steps never reach it again")
            };
            let file = self.bodies.get(*from).map_or(0, |body| body.file);
            self.refuse(file, edge.at, ids::STEPS_CYCLE, message, ids::STEPS_CYCLE.remedy());
        }
        // Each body after every body it reaches: its depth is one more than
        // the deepest of them. A loop's closing edge reaches a body not yet
        // worked out, which counts nothing; the loop is refused above.
        let mut depth = vec![0usize; edges.len()]; // unmetered: one for each body, charged as the edges were made
        for &index in self.meter.each(&walked.order) {
            let deepest = edges
                .get(index)
                .map_or(0, |out| self.meter.each(out.iter()).map(|edge| depth.get(edge.to).copied().unwrap_or(0)).max().unwrap_or(0));
            let mine = deepest.saturating_add(1);
            if let Some(at) = depth.get_mut(index) {
                *at = mine;
            }
            // Refused where the chain first passes the limit, not at each
            // send above it. Held whenever the reader refused a line: a line
            // read into the wrong send's steps makes chains no one wrote.
            if mine == MAX_STEPS_DEPTH.saturating_add(1) && !self.read_refused {
                let name = self.body_name(index);
                let message = format!("`{name}`'s steps start sends with steps {mine} deep, and a call starts at most {MAX_STEPS_DEPTH} deep");
                let (file, at) = self.bodies.get(index).map_or((0, Span::default()), |body| (body.file, body.syntax.name.span));
                self.refuse(file, at, ids::LIMIT_STEPS_DEPTH, message, ids::LIMIT_STEPS_DEPTH.remedy());
            }
        }
    }

    /// The `let`s that wait for an answer, across every send's steps: each
    /// is a mutation of the server program (`limit.steps_lets`).
    fn steps_awaited(&mut self) {
        let mut total = 0usize;
        for index in self.meter.each(0..self.bodies.len()) {
            let held = self.bodies.get(index).and_then(|body| body.checked.as_ref()).map_or(0, |checked| checked.awaited.len());
            let before = total;
            total = total.saturating_add(held);
            if before <= MAX_STEPS_AWAITED && total > MAX_STEPS_AWAITED {
                let name = self.body_name(index);
                let message = format!(
                    "the steps of every send wait for at most {MAX_STEPS_AWAITED} answers together, and `{name}`'s bring them to {total}"
                );
                let (file, at) = self.bodies.get(index).map_or((0, Span::default()), |body| (body.file, body.syntax.name.span));
                self.refuse(file, at, ids::LIMIT_STEPS_LETS, message, ids::LIMIT_STEPS_LETS.remedy());
            }
        }
    }

    /// Narrow rule for steps beneath a `source server` line: only media chains
    /// are accepted. Each line must be a `let` calling `picture(...)` from
    /// `nuxie/media`, calling another `source server` media chain, or computing
    /// a plain value from parameters and earlier `let`s; and the chain must
    /// call at least one `nuxie/media` maker (directly or through another
    /// `source server` media chain). Anything else is refused with
    /// `steps.place`.
    fn validate_source_media_chains(&mut self) {
        let count = self.bodies.len();
        let mut rejected_step: Vec<bool> = vec![false; count];
        for index in self.meter.each(0..count) {
            let Some(body) = self.bodies.get(index) else { continue };
            let StepsOf::Extern(ext) = body.of else { continue };
            if !self.externs.get(ext.0).is_some_and(|info| info.source) {
                continue;
            }
            let Some(checked) = body.checked.as_ref() else { continue };
            let file = body.file;
            let mut bad: Vec<(Span, String)> = Vec::new();
            for step in &checked.steps {
                match step {
                    Step::Let { .. } => {}
                    Step::SendInto { span, ext: target, .. } => {
                        if self.is_media_maker(target.0) {
                            continue;
                        }
                        let is_source_chain = self
                            .externs
                            .get(target.0)
                            .is_some_and(|info| info.source && info.syntax.body.is_some());
                        if is_source_chain {
                            continue;
                        }
                        let callee = self
                            .externs
                            .get(target.0)
                            .map_or("call", |info| info.syntax.name.text.as_str());
                        let is_source = self.externs.get(target.0).is_some_and(|info| info.source);
                        let what = if is_source {
                            format!("`{callee}(…)` reads from outside the folder")
                        } else {
                            format!("`{callee}(…)` is a `{}`", words::SEND)
                        };
                        bad.push((
                            *span,
                            format!(
                                "{what}, and a `{source}` with `{needs} {server}` steps only makes pictures from `nuxie/media`: move a line that changes something or reads the person beneath a `{send}` with `{needs} {server}`",
                                source = words::SOURCE,
                                needs = words::NEEDS,
                                server = words::SERVER,
                                send = words::SEND,
                            ),
                        ));
                    }
                    Step::Send { span, send, .. } => {
                        let callee = self
                            .sends
                            .get(send.0)
                            .map_or("send", |info| info.syntax.name.text.as_str());
                        bad.push((
                            *span,
                            format!(
                                "`{callee}(…)` changes something, and a `{source}` with `{needs} {server}` steps only makes pictures from `nuxie/media`: move a line that changes something or reads the person beneath a `{send}` with `{needs} {server}`",
                                source = words::SOURCE,
                                needs = words::NEEDS,
                                server = words::SERVER,
                                send = words::SEND,
                            ),
                        ));
                    }
                    Step::If { span, .. } | Step::Match { span, .. } => {
                        bad.push((
                            *span,
                            format!(
                                "a `{source}` with `{needs} {server}` steps only takes `{let_}` lines that make pictures from `nuxie/media` or compute plain values, ending with the answer: write a choice as a value in a `{let_}`, or move the lines beneath a `{send}` with `{needs} {server}`",
                                source = words::SOURCE,
                                needs = words::NEEDS,
                                server = words::SERVER,
                                let_ = words::LET,
                                send = words::SEND,
                            ),
                        ));
                    }
                    Step::Assign { span, .. }
                    | Step::Request { span, .. }
                    | Step::Clear { span, .. }
                    | Step::Action { span, .. }
                    | Step::Prop { span, .. }
                    | Step::Refresh { span, .. }
                    | Step::Fire { span, .. }
                    | Step::Haptic { span, .. } => {
                        bad.push((
                            *span,
                            format!(
                                "a `{source}` with `{needs} {server}` steps only makes pictures from `nuxie/media`: move a line that changes something or reads the person beneath a `{send}` with `{needs} {server}`",
                                source = words::SOURCE,
                                needs = words::NEEDS,
                                server = words::SERVER,
                                send = words::SEND,
                            ),
                        ));
                    }
                }
            }
            if !bad.is_empty() {
                if let Some(flag) = rejected_step.get_mut(index) {
                    *flag = true;
                }
                for (at, message) in bad {
                    self.refuse(file, at, ids::STEPS_PLACE, message, ids::STEPS_PLACE.remedy());
                }
                if let Some(body) = self.bodies.get_mut(index) {
                    body.checked = None;
                }
            }
        }

        // Second pass: every remaining `source server` body must reach at least
        // one `nuxie/media` maker (directly or through another `source server`
        // media chain). Skip cascading when the only callee was already refused
        // above.
        for index in self.meter.each(0..count) {
            if rejected_step.get(index).copied().unwrap_or(false) {
                continue;
            }
            let Some(body) = self.bodies.get(index) else { continue };
            let StepsOf::Extern(ext) = body.of else { continue };
            if !self.externs.get(ext.0).is_some_and(|info| info.source) {
                continue;
            }
            let Some(checked) = body.checked.as_ref() else { continue };
            if self.source_uses_media(ext.0) {
                continue;
            }
            let calls_refused_source = checked.steps.iter().any(|step| match step {
                Step::SendInto { ext: target, .. } => self
                    .bodies
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.of == StepsOf::Extern(*target))
                    .is_some_and(|(idx, b)| rejected_step.get(idx).copied().unwrap_or(false) || b.checked.is_none()),
                _ => false,
            });
            if calls_refused_source {
                if let Some(body) = self.bodies.get_mut(index) {
                    body.checked = None;
                }
                continue;
            }
            let file = body.file;
            let at = body.lines.span;
            let name = body.syntax.name.text.as_str();
            let message = format!(
                "`{name}` is a `{source}` with `{needs} {server}` steps that make no picture: a `{source}` with steps only makes pictures from `nuxie/media`. Move lines that change something or read the person beneath a `{send}` with `{needs} {server}`, or write a `{fn_}` for a plain value",
                source = words::SOURCE,
                needs = words::NEEDS,
                server = words::SERVER,
                send = words::SEND,
                fn_ = words::FN,
            );
            self.refuse(file, at, ids::STEPS_PLACE, message, ids::STEPS_PLACE.remedy());
            if let Some(body) = self.bodies.get_mut(index) {
                body.checked = None;
            }
        }
    }

    /// The body of steps a send has, by the send's declaration.
    pub(super) fn steps_of(&self, of: StepsOf) -> Option<usize> {
        self.body_of(of)
    }
}

/// How many lines one step is written as in place: one, and the lines of
/// an `if`'s branches, or a `match`'s cases, that hold no `let` that waits.
fn lines_in(step: &Step) -> usize {
    match step {
        Step::If { then, otherwise, .. } if !cuts(then) && !otherwise.as_deref().is_some_and(cuts) => {
            let inner: usize = then.iter().chain(otherwise.iter().flatten()).map(lines_in).sum(); // unmetered: each line once
            inner.saturating_add(1)
        }
        // unmetered: each line once
        Step::Match { cases, .. } if !cases.iter().any(|case| cuts(&case.steps)) => {
            let inner: usize = cases.iter().flat_map(|case| case.steps.iter()).map(lines_in).sum(); // unmetered: each line once
            inner.saturating_add(1)
        }
        _ => 1,
    }
}
