//! Actions, routes, `on` lines and tasks: what runs, what each line writes,
//! and where each root action may run (the machine document, section 7).
//!
//! An action's lines are typed once. Then the actions of a component are
//! walked as a graph, each action after those it runs on a line and the
//! `then` of each mutation it sends into ([`graph::walk`]): a loop is
//! `action.recursive`,
//! and in that order each action's writes and home are worked out from its
//! own lines and the finished writes and homes of the actions it runs.
//!
//! Checking that one path writes a state once costs, for each line that
//! runs another action, the number of states that action writes: at most
//! the lines of a component times its states.

use std::collections::BTreeSet;

use crate::hashed::{HashMap, HashSet};

use super::expr::{CaseAt, Callee, Found, Place, Space, case_name, checks, first_name, path_key};
use super::graph::{self, Edge};
use super::names::ValueWord;
use super::router::Handing;
use super::expected::{Condition, Expected, Plain, Set};
use super::near::{Missing, Needs, Pick, Reads, Role, Said, Stray, Takes, Unknown, Verdict, What, given_each, holds_action, listed};
use super::steps::{steps_reach_said, steps_value_alone_said};
use super::types::{Fit, Use, bare, fits, is_poison, poison};
use super::meter::Meter;
use super::scope::{Checked, Matched};
use super::{Bare, Checker, Clock, Cx, Grows, Item, Member, Outside, PhoneRead, Prepared, Settles, Site, Walked};
use crate::checked::{
    self as out, ComponentId, ExternId, Fill, Frequency, Home, Request, Schedule, SendId,
    Step, StepCase, TaskDecl, Ty,
};
use crate::refusals::{self as ids, Edit, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Pos, Side, Span};
use crate::words;
use crate::limits::max_calls_for_budget;

/// Duration in milliseconds, returning `None` on overflow.
fn duration_millis(d: &syn::Duration) -> Option<i64> {
    let unit_ms: i64 = match d.unit {
        syn::Unit::Milliseconds => 1,
        syn::Unit::Seconds => 1_000,
        syn::Unit::Minutes => 60_000,
        syn::Unit::Hours => 3_600_000,
        syn::Unit::Days => 86_400_000,
    };
    i64::from(d.count).checked_mul(unit_ms)
}

/// Extract a compile-time numeric literal (including unary minus) from a syntax expression.
fn haptic_number_literal(value: &syn::Expr) -> Option<f64> {
    match &value.kind {
        syn::ExprKind::Number(n) => Some(*n),
        syn::ExprKind::Negative(inner) => match inner.kind {
            syn::ExprKind::Number(n) => Some(-n),
            _ => None,
        },
        _ => None,
    }
}

/// A name given to `track` or `count`, written out, as one number for the
/// walk of a component's actions for `count.after_track`. The name is a
/// text literal, as long as its author wrote it, so it is hashed once
/// where it is written, charged by its length ([`CountWalk::name`]), and
/// what the walk keeps, copies and compares is this number, never the
/// text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Name(usize);

/// What one action does that `count.after_track` judges in the actions
/// that run it: the names it may track, and its reads of `count` that no
/// track of its own comes before, its own or in an action it runs.
#[derive(Debug, Clone, Default)]
struct Counted<'w> {
    tracked: Vec<Name>,
    reads: Vec<CountRead<'w>>,
}

/// A read of the root that is `nuxie/person`'s `count` of a name written
/// out ([`Checker::counted`]): its name, the name it counts and the span
/// it is given, as written.
#[derive(Debug, Clone)]
struct Counts {
    read: String,
    event: String,
    within: Option<syn::Duration>,
}

/// One read of a count of a name written out, in an action: the name
/// counted, the count it reads ([`Counts`]), borrowed for the message,
/// and where it is read.
#[derive(Debug, Clone, Copy)]
struct CountRead<'w> {
    event: Name,
    counts: &'w Counts,
    at: Span,
}

/// The walk of one action for `count.after_track`: its file and name,
/// what each action it may run does ([`Counted`]), the reads it keeps,
/// the places refused so far in the component, each refused once, and
/// the names met so far in the component, each by its number.
struct CountWalk<'s, 'r, 'w> {
    file: usize,
    action: &'s str,
    /// The root's reads, by position: each count of a name written out.
    counts: &'w [Option<Counts>],
    summaries: &'s [Counted<'w>],
    reads: Vec<CountRead<'w>>,
    refused: &'r mut Vec<Span>,
    names: &'r mut HashMap<&'w str, Name>,
}

impl<'w> CountWalk<'_, '_, 'w> {
    /// The number of `text`, a name written out where it is read or
    /// tracked: hashing it costs a unit a byte, charged here, once for
    /// each place it is written. `None` once the budget is spent.
    fn name(&mut self, meter: &Meter, text: &'w str) -> Option<Name> {
        if !meter.charge(text.len()) {
            return None;
        }
        let next = Name(self.names.len());
        Some(*self.names.entry(text).or_insert(next))
    }
}

/// A send into a mutation that has a `then`: the root action the `then`
/// runs once the answer lands, for the rules on where it may run.
#[derive(Debug, Clone, Copy)]
pub(super) struct BindAt {
    pub action: usize,
}

/// Provenance of a state write performed indirectly through a callee action.
#[derive(Debug, Clone, Copy)]
pub(super) struct WriteOrigin {
    /// Immediate callee action invoked at the call-site span.
    pub callee: usize,
    /// Leaf action containing the direct `state = ...` assignment.
    pub leaf_action: usize,
    /// Span of the direct `state = ...` assignment inside `leaf_action`.
    pub assign_span: Span,
}

/// One state written by an action, carrying its step span and optional
/// indirect callee witness provenance.
#[derive(Debug, Clone, Copy)]
pub(super) struct ActionWrite {
    pub state: usize,
    pub at: Span,
    pub origin: Option<WriteOrigin>,
}

/// An action's lines, checked, and what the walk works out from them.
pub(super) struct ActionWork {
    pub steps: Vec<Step>,
    /// Every state it writes, its own and the actions' it runs on a line,
    /// with the write span and optional indirect callee provenance.
    pub writes: Vec<ActionWrite>,
    pub home: Home,
    /// The actions it runs on a line and the `then` of each mutation it
    /// sends into, for the loop walk.
    pub edges: Vec<Edge>,
    /// The actions it runs on a line.
    pub lines: Vec<usize>,
    /// The `then` of each mutation it sends into.
    pub binds: Vec<BindAt>,
    /// It presents, makes a `send client`, or reads what only the
    /// person's device knows ([`Checker::reads_phone_fact`]), itself.
    pub client: bool,
    /// It presents, makes a `send client` or reads what only her device
    /// knows, itself: `client`, whatever it reads.
    pub calls_client: bool,
    /// It sends into a mutation with a `send server` itself.
    pub server: bool,
    /// It makes a `send server` itself.
    pub reaches_server: bool,
    /// Where its lines may run wherever they are written, its own body or
    /// in the place of a line that runs it: [`Self::home`] but for storing
    /// a router it was handed, which is said of the whole body the lines
    /// are written into ([`Handing::presents`]).
    pub in_place: Home,
    /// What its body, with the lines of each action it runs written in
    /// their place, holds of the root's router ([`Checker::handing`]).
    pub handing: Handing,
    /// In steps beneath a send, each `let` that waits for a call's answer
    /// ([`Checker::server_step`]).
    pub awaited: Vec<out::Awaited>,
    /// Inferred built-in core capabilities (`ui`, `client`, `server`, `host_ui`,
    /// `draft`) required by this action directly or transitively.
    pub core_needs: crate::capabilities::CoreNeeds,
    /// Whether this action (or any action it calls / binds) explicitly declared
    /// `needs server` on an `action` header (distinct from server externs
    /// which standalone mode already refuses at their own declarations).
    pub declared_server: bool,
    /// Inferred static domain capabilities required by this action directly or
    /// transitively (checked when an explicit `needs` clause is written).
    pub domain_needs: std::collections::BTreeSet<String>,
}

impl ActionWork {
    pub(super) fn new() -> Self {
        Self {
            steps: Vec::new(),
            writes: Vec::new(),
            home: Home::Either,
            edges: Vec::new(),
            lines: Vec::new(),
            binds: Vec::new(),
            client: false,
            calls_client: false,
            server: false,
            reaches_server: false,
            in_place: Home::Either,
            handing: Handing::default(),
            awaited: Vec::new(),
            core_needs: crate::capabilities::CoreNeeds::default(),
            declared_server: false,
            domain_needs: std::collections::BTreeSet::new(),
        }
    }
}

/// How many types a message lists before `…`.
const LISTED: usize = 5;

/// What a name written where an action or a request belongs denotes.
pub(super) enum Runnable {
    Action(usize),
    /// An action prop of the component, by position, where one is taken
    /// ([`Checker::runnable`]).
    Prop(usize),
    /// A request, by the word written.
    Request(ValueWord),
}

/// What gives a value of its own the name [`Checker::name_free`] checks.
#[derive(Clone, Copy)]
enum Declared<'w> {
    /// A `let`.
    Let,
    /// A `for` in a view, naming its item or its index, the word given.
    Row(&'w str),
    /// A `case some(v)`, whose name hides, for its case, whatever else in
    /// reach has it.
    Case,
}

/// Where the name of what `expr` runs is written: the whole of a name, or
/// a call's name.
fn name_span(expr: &syn::Expr) -> Span {
    match &expr.kind {
        syn::ExprKind::Call { name, .. } => name.span,
        _ => expr.span,
    }
}

/// The name an expression is written with, and what it is handed: `x`,
/// or `x(…)`. `None` for anything else.
pub(super) fn called(expr: &syn::Expr) -> Option<(&str, &[syn::Argument])> {
    match &expr.kind {
        syn::ExprKind::Name(name) => Some((name.as_str(), &[])),
        syn::ExprKind::Call { name, arguments } => Some((name.text.as_str(), arguments.as_slice())),
        _ => None,
    }
}

/// The one parameter of [`crate::library::SUBMIT`], by the name its
/// library writes: the value submitted, which a call may name.
const SUBMIT_PARAMETER: &str = "answers";

impl<'a> Checker<'a> {
    /// Phase 6: every component's actions, then the root's `on` lines and
    /// tasks, what their conditions read that is saved, then the rules
    /// that need every root action's home.
    pub(super) fn flow(&mut self) {
        for component in self.meter.each(0..self.components.len()) {
            self.actions(component);
        }
        let root = self.root;
        self.hearings(root);
        self.tasks(root);
        self.conditions_saved(root);
        self.away(root);
        self.web_entry_routes(root);
        for component in self.meter.each(0..self.components.len()) {
            if self.components.get(component).is_some_and(|info| !info.root && info.recording_syntax) {
                self.hearings(component);
                self.tasks(component);
            }
        }
    }

    fn actions(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let file = info.file;
        let syntaxes = info.action_syntax.clone();
        let mut works = Vec::new();
        let mut phone = Prepared::default();
        let mut grown = Prepared::default();
        let root = info.root;
        for (index, action) in self.meter.each(syntaxes.iter().enumerate()) {
            let receives = self
                .components
                .get(component)
                .and_then(|info| info.receives.get(index))
                .cloned()
                .unwrap_or_default();
            let mut cx = self.cx(Site::Component(component)).with_locals(self.meter, &action.receives, &action.untyped, &receives);
            let mut work = ActionWork::new();
            work.steps = self.steps(&mut cx, &action.steps, &mut work);
            work.calls_client = work.client;
            // A line that reads what only the person's device knows runs
            // there: the server is never told it.
            if self.steps_phone_read(component, &work.steps, &mut phone).is_some() {
                work.client = true;
                work.core_needs.client = true;
            }
            // Collect core and domain capabilities required by any `resource`
            // or asked `source` reads in this action's expressions (directly
            // or through derives, facts, and functions).
            let mut expr_core = crate::capabilities::CoreNeeds::default();
            let mut expr_domain = BTreeSet::new();
            self.steps_expr_needs(component, &work.steps, &mut expr_core, &mut expr_domain);
            work.core_needs.merge(expr_core);
            for cap in self.meter.each(expr_domain) {
                work.domain_needs.insert(cap);
            }
            if work.core_needs.server {
                work.reaches_server = true;
            }
            // A root action holding a `push`, a `replace`, a `go` or an `open`
            // anywhere in its lines may show a component that was not
            // showing, wherever its stack goes: the plan counts it as
            // presenting, as it counts a router the action was handed
            // stored in the root's router ([`Handing::presents`]).
            if root && self.steps_grow_router(component, &work.steps, &mut grown) {
                work.client = true;
                work.core_needs.ui = true;
            }
            works.push(work);
        }
        let edges: Vec<Vec<Edge>> = self.meter.each(works.iter()).map(|work| work.edges.clone()).collect();
        let walked = graph::walk(&edges, self.meter);
        for (from, edge) in self.meter.each(&walked.loops) {
            let name = syntaxes.get(*from).map_or("", |action| action.name.text.as_str());
            let message = format!("this reaches `{name}` again, and an action has no loops");
            self.refuse(file, edge.at, ids::ACTION_RECURSIVE, message, ids::ACTION_RECURSIVE.remedy());
        }
        for &index in self.meter.each(&walked.order) {
            let Some(work) = works.get(index) else { continue };
            let mut current = HashMap::new();
            let written = self.writes(file, component, &works, &work.steps, &mut current);
            let mut writes: Vec<ActionWrite> = written;
            self.meter.charge(writes.len());
            writes.sort_by_key(|entry| entry.state); // unmetered: charged above, as long as the list
            writes.dedup_by_key(|entry| entry.state);
            let (mut client, mut server) = (work.client, work.server);
            let mut reaches_server = work.reaches_server;
            let mut core_needs = work.core_needs;
            let mut declared_server = work.declared_server;
            let mut domain_needs = work.domain_needs.clone();
            // A line that runs an action is written as its lines.
            for line in self.meter.each(&work.lines) {
                if let Some(callee) = works.get(*line) {
                    match callee.in_place {
                        Home::Client => client = true,
                        Home::Server => server = true,
                        Home::Either => {}
                    }
                    reaches_server |= callee.reaches_server;
                    declared_server |= callee.declared_server;
                    core_needs.merge(callee.core_needs);
                    for cap in self.meter.each(&callee.domain_needs) {
                        domain_needs.insert(cap.clone());
                    }
                }
            }
            // An answer lands where its send was made, so an action that
            // sends into a mutation whose `then` needs a client needs one
            // itself. The walk has finished each `then` before this one.
            for bind in self.meter.each(&work.binds) {
                if let Some(callee) = works.get(bind.action) {
                    if callee.home == Home::Client {
                        client = true;
                    }
                    reaches_server |= callee.reaches_server;
                    declared_server |= callee.declared_server;
                    core_needs.merge(callee.core_needs);
                    if callee.handing.presents() {
                        core_needs.ui = true;
                    }
                    for cap in self.meter.each(&callee.domain_needs) {
                        domain_needs.insert(cap.clone());
                    }
                }
            }
            // Storing a router it was handed needs the person's phone, said
            // of the whole body, the lines of the actions it runs among it.
            // Keep `core_needs` strictly in-place (matching `in_place`) so
            // caller `handing` analysis is not tainted by callee parameters.
            let receives = self.components.get(component).and_then(|info| info.receives.get(index)).map_or(&[][..], Vec::as_slice);
            let handing = self.handing(component, &work.steps, receives, &works);
            let mut body_core_needs = core_needs;
            if handing.presents() {
                body_core_needs.ui = true;
            }
            // Optional explicit `needs` clause on the action: validate syntax
            // and enforce `inferred ⊆ declared`.
            if let Some(action_syn) = syntaxes.get(index)
                && !action_syn.needs.is_empty()
            {
                match crate::capabilities::parse_needs_clause(&action_syn.needs) {
                    Ok(Some(declared)) => {
                        if let Some(bad) = declared.first_param_pattern() {
                            let message = format!(
                                "`needs {}` on an `action` cannot use `<param>` placeholders",
                                bad.pattern
                            );
                            self.refuse(
                                file,
                                bad.span,
                                ids::CAPABILITY_INVALID_ANNOTATION,
                                message,
                                ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                            );
                        } else {
                            let missing = declared.missing_against(body_core_needs, &domain_needs);
                            if !missing.is_empty() {
                                let quoted = crate::capabilities::format_quoted_caps(&missing);
                                let message = format!(
                                    "action `{}` uses {quoted}, which is not listed in its `needs` clause",
                                    action_syn.name.text
                                );
                                self.refuse(
                                    file,
                                    action_syn.name.span,
                                    ids::ACTION_NEEDS,
                                    message,
                                    ids::ACTION_NEEDS.remedy(),
                                );
                            }
                            let declared_core = crate::capabilities::CoreNeeds::from_declared(&declared);
                            core_needs.merge(declared_core);
                            for cap in self.meter.each(declared.static_domain_ids()) {
                                domain_needs.insert(cap);
                            }
                            if declared_core.needs_client() {
                                client = true;
                            }
                            if declared_core.server {
                                server = true;
                                reaches_server = true;
                                declared_server = true;
                            }
                        }
                    }
                    Ok(None) => {}
                    Err((span, message)) => {
                        self.refuse(
                            file,
                            span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                    }
                }
            }
            let in_place = if client {
                Home::Client
            } else if server {
                Home::Server
            } else {
                Home::Either
            };
            let home = if handing.presents() || core_needs.needs_client() {
                Home::Client
            } else {
                in_place
            };
            if let Some(work) = works.get_mut(index) {
                work.writes = writes;
                work.in_place = in_place;
                work.handing = handing;
                work.home = home;
                work.reaches_server = reaches_server || core_needs.server;
                work.core_needs = core_needs;
                work.declared_server = declared_server;
                work.domain_needs = domain_needs;
            }
        }
        // A `count` read after a `track` of the same name on a path through
        // an action, in its own lines or in an action it runs
        // (`count.after_track`). The walk finishes each action an action
        // runs before it, so what that one may track, and the reads in it
        // no track of its own comes before, are known.
        let counts = if component == self.root { self.counted(component) } else { Vec::new() };
        let mut summaries: Vec<Counted<'_>> = Vec::new();
        for _ in self.meter.each(0..works.len()) {
            summaries.push(Counted::default());
        }
        let (mut refused, mut names) = (Vec::new(), HashMap::new());
        for &index in self.meter.each(&walked.order) {
            let Some(work) = works.get(index) else { continue };
            let name = syntaxes.get(index).map_or("", |action| action.name.text.as_str());
            let mut made = Vec::new();
            let mut walk = CountWalk { file, action: name, counts: &counts, summaries: &summaries, reads: Vec::new(), refused: &mut refused, names: &mut names };
            self.count_after_track(&mut walk, &work.steps, &mut made);
            let reads = walk.reads;
            if let Some(slot) = summaries.get_mut(index) {
                *slot = Counted { tracked: made, reads };
            }
        }
        if let Some(info) = self.components.get_mut(component) {
            info.actions = works;
        }
    }

    /// The names these lines may have tracked by their end, added to
    /// `made`, which holds what the path tracked before them, written out
    /// (`track("offer_shown")`); a read of `count` of one of those names,
    /// written out too, refused where it is read (`count.after_track`),
    /// in these lines or in an action they run. A read no track before it
    /// on its path names is kept in the walk's `reads`, for the actions
    /// that run this one. Each side of an `if` starts from what was
    /// tracked before the `if`, so a track on one side is not before a
    /// read on the other; after it, either side's may have been. Each
    /// name is held by its number ([`Name`]), so a summary handed to every
    /// action that runs its action copies and compares no text.
    fn count_after_track<'w>(&mut self, walk: &mut CountWalk<'_, '_, 'w>, steps: &'w [Step], made: &mut Vec<Name>) {
        for step in self.meter.each(steps) {
            match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => self.count_read(walk, value, made),
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => {}
                Step::Haptic { preset, intensity, .. } => {
                    self.count_read(walk, preset, made);
                    if let Some(intensity) = intensity {
                        self.count_read(walk, intensity, made);
                    }
                }
                Step::SendInto { arguments, .. } => {
                    for argument in self.meter.each(arguments) {
                        self.count_read(walk, &argument.value, made);
                    }
                }
                Step::Send { send, arguments, .. } => {
                    for argument in self.meter.each(arguments) {
                        self.count_read(walk, &argument.value, made);
                    }
                    let Some(text) = self.tracked_name(*send, arguments) else { continue };
                    let Some(name) = walk.name(self.meter, text) else { return };
                    self.meter.charge(made.len());
                    if !made.contains(&name) {
                        made.push(name);
                    }
                }
                Step::Action { action: run, arguments, .. } => {
                    for argument in self.meter.each(arguments) {
                        self.count_read(walk, argument, made);
                    }
                    let summaries = walk.summaries;
                    let Some(callee) = summaries.get(*run) else { continue };
                    // The reads in the action it runs come after every
                    // track made before this line, in the same run.
                    for read in self.meter.each(&callee.reads) {
                        self.meter.charge(made.len());
                        if made.contains(&read.event) {
                            self.count_refused(walk, read);
                        } else {
                            self.count_kept(walk, *read);
                        }
                    }
                    for name in self.meter.each(&callee.tracked) {
                        self.meter.charge(made.len());
                        if !made.contains(name) {
                            made.push(*name);
                        }
                    }
                }
                Step::Prop { arguments, .. } => {
                    for argument in self.meter.each(arguments) {
                        self.count_read(walk, argument, made);
                    }
                }
                Step::If { condition, then, otherwise, .. } => {
                    self.count_read(walk, condition, made);
                    self.meter.charge(made.len().saturating_mul(2));
                    let mut yes = made.clone();
                    self.count_after_track(walk, then, &mut yes);
                    let mut no = made.clone();
                    if let Some(otherwise) = otherwise {
                        self.count_after_track(walk, otherwise, &mut no);
                    }
                    for name in self.meter.each(yes.into_iter().chain(no)) {
                        self.meter.charge(made.len());
                        if !made.contains(&name) {
                            made.push(name);
                        }
                    }
                }
                Step::Match { subject, cases, .. } => {
                    self.count_read(walk, subject, made);
                    let mut after: Vec<Name> = Vec::new();
                    for case in self.meter.each(cases) {
                        self.meter.charge(made.len());
                        let mut one = made.clone();
                        self.count_after_track(walk, &case.steps, &mut one);
                        for name in self.meter.each(one) {
                            self.meter.charge(after.len());
                            if !after.contains(&name) {
                                after.push(name);
                            }
                        }
                    }
                    for name in self.meter.each(after) {
                        self.meter.charge(made.len());
                        if !made.contains(&name) {
                            made.push(name);
                        }
                    }
                }
            }
        }
    }

    /// Each read of `count` in `value`: of a name in `made`, refused
    /// (`count.after_track`); of any other, kept in the walk's `reads`.
    /// One node costs a unit.
    fn count_read<'w>(&mut self, walk: &mut CountWalk<'_, '_, 'w>, value: &'w out::Expr, made: &[Name]) {
        let mut left = vec![value];
        while let Some(expr) = left.pop() {
            if !self.meter.charge(1) {
                return;
            }
            let counts = walk.counts;
            if let Some(counts) = count_of(counts, expr) {
                let Some(event) = walk.name(self.meter, counts.event.as_str()) else { return };
                let read = CountRead { event, counts, at: expr.span };
                self.meter.charge(made.len());
                if made.contains(&read.event) {
                    self.count_refused(walk, &read);
                } else {
                    self.count_kept(walk, read);
                }
            }
            expr.each_part(&mut |part| left.push(part));
        }
    }

    /// `read` kept for the actions that run the walk's action, once for
    /// its place.
    fn count_kept<'w>(&mut self, walk: &mut CountWalk<'_, '_, 'w>, read: CountRead<'w>) {
        self.meter.charge(walk.reads.len());
        if !walk.reads.iter().any(|kept| kept.at == read.at) {
            walk.reads.push(read);
        }
    }

    /// `read` refused, once for its place: a run of the walk's action
    /// tracks its name before it. The message quotes the name, and is
    /// charged by its length where it is kept ([`Self::refuse`]).
    fn count_refused(&mut self, walk: &mut CountWalk<'_, '_, '_>, read: &CountRead<'_>) {
        self.meter.charge(walk.refused.len());
        if walk.refused.contains(&read.at) {
            return;
        }
        walk.refused.push(read.at);
        let (_, count) = crate::library::COUNT;
        let (_, track) = crate::library::TRACK;
        let CountRead { counts: Counts { read, event, within }, at, .. } = read;
        let within = within.map(|span| format!(", {}={}", crate::library::COUNT_PARAMETERS[1], span.written())).unwrap_or_default();
        let message = format!(
            "`{}` reads `{read}` after `{track}(\"{event}\")`; `{read}` is `{count}(\"{event}\"{within})` from before the action ran, so it does not hold that track",
            walk.action
        );
        self.refuse(walk.file, *at, ids::COUNT_AFTER_TRACK, message, ids::COUNT_AFTER_TRACK.remedy());
    }

    /// Each read of `component`, the root, by position: what it counts and
    /// over how long, when it is a count ([`Checker::is_count`]) of a name
    /// written out, and a span written out or none. One read costs a unit
    /// and its arguments one each.
    fn counted(&self, component: usize) -> Vec<Option<Counts>> {
        let Some(info) = self.components.get(component) else { return Vec::new() };
        let mut out = Vec::new();
        for read in self.meter.each(&info.reads) {
            out.push(self.counts_of(read));
        }
        out
    }

    /// What `read` counts, as [`Self::counted`] keeps it.
    fn counts_of(&self, read: &out::ReadDecl) -> Option<Counts> {
        if !read.count {
            return None;
        }
        let info = self.externs.get(read.source.0)?;
        let [event, within] = crate::library::COUNT_PARAMETERS.map(|field| info.signature.by_name.get(field).copied());
        self.meter.charge(read.arguments.len().saturating_mul(2));
        let given = |parameter: Option<usize>| {
            // unmetered: charged above, once for each look.
            let mut cur = read.arguments.iter().find(|argument| matches!(argument.to, out::To::Parameter(at) if Some(at) == parameter)).map(|argument| &argument.value)?;
            while let out::ExprKind::As(inner) = &cur.kind {
                if !self.meter.charge(1) {
                    break;
                }
                cur = inner;
            }
            Some(&cur.kind)
        };
        let Some(out::ExprKind::Text(event)) = given(event) else { return None };
        let within = match given(within) {
            Some(out::ExprKind::Duration(span)) => Some(*span),
            _ => None,
        };
        self.meter.charge(event.len().saturating_add(read.name.text.len()));
        Some(Counts { read: read.name.text.clone(), event: event.clone(), within })
    }

    /// The name a send of `nuxie/person`'s `track` records, written out.
    fn tracked_name<'e>(&self, send: SendId, arguments: &'e [out::Argument]) -> Option<&'e str> {
        let info = self.sends.get(send.0)?;
        let (path, name) = crate::library::TRACK;
        if info.syntax.name.text != name || !self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path) {
            return None;
        }
        let parameter = info.signature.by_name.get(crate::library::TRACK_NAME).copied();
        self.meter.charge(arguments.len());
        // unmetered: charged above.
        let argument = arguments.iter().find(|argument| matches!(argument.to, out::To::Parameter(at) if Some(at) == parameter))?;
        let mut cur = &argument.value;
        while let out::ExprKind::As(inner) = &cur.kind {
            if !self.meter.charge(1) {
                break;
            }
            cur = inner;
        }
        match &cur.kind {
            out::ExprKind::Text(text) => Some(text.as_str()),
            _ => None,
        }
    }

    /// A read of what only the person's device knows
    /// ([`Checker::reads_phone_fact`]) in a value written on one of these
    /// lines, or on a line beneath them, the last line's first. One line
    /// costs a unit.
    fn steps_phone_read(&self, component: usize, steps: &[Step], walk: &mut Prepared<Option<PhoneRead>>) -> Option<PhoneRead> {
        let mut left: Vec<&Step> = steps.iter().collect(); // unmetered: charged as each is taken
        while let Some(step) = left.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let reads = |expr: &out::Expr, walk: &mut Prepared<Option<PhoneRead>>| self.reads_phone_fact(component, expr, walk);
            let found = match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => reads(value, walk),
                Step::If { condition, then, otherwise, .. } => {
                    left.extend(self.meter.each(then.iter()));
                    left.extend(self.meter.each(otherwise.iter().flatten()));
                    reads(condition, walk)
                }
                Step::Match { subject, cases, .. } => {
                    left.extend(self.meter.each(cases.iter().flat_map(|case| case.steps.iter())));
                    reads(subject, walk)
                }
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => None,
                Step::Haptic { preset, intensity, .. } => {
                    reads(preset, walk).or_else(|| intensity.as_ref().and_then(|expr| reads(expr, walk)))
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    self.meter.each(arguments.iter()).find_map(|argument| reads(&argument.value, walk))
                }
                Step::Action { arguments, .. } | Step::Prop { arguments, .. } => self.meter.each(arguments.iter()).find_map(|argument| reads(argument, walk)),
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }

    /// A read of what only the person's device knows in what the root's
    /// `action` runs, when what it runs shows no component: its own lines,
    /// the actions it runs on a line and the `then` of each mutation it
    /// sends into, however far down ([`Self::steps_phone_read`]). One that
    /// shows a component gives none: that is what it is refused for. One
    /// action costs a unit.
    fn quiet_phone_read(&self, root: usize, action: usize) -> Option<PhoneRead> {
        let works = self.components.get(root).map(|info| info.actions.as_slice()).unwrap_or_default();
        let mut walk = Prepared::default();
        let mut grown = Prepared::default();
        let mut found = None;
        let mut seen = vec![false; works.len()]; // unmetered: one mark for each action, charged as the actions were walked
        let mut left = vec![action];
        while let Some(at) = left.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            match seen.get_mut(at) {
                Some(seen) if !*seen => *seen = true,
                _ => continue,
            }
            let Some(work) = works.get(at) else { continue };
            if work.calls_client || work.handing.presents() || self.steps_grow_router(root, &work.steps, &mut grown) {
                return None;
            }
            if found.is_none() {
                found = self.steps_phone_read(root, &work.steps, &mut walk);
            }
            left.extend(self.meter.each(work.lines.iter().copied()));
            left.extend(self.meter.each(work.binds.iter().map(|bind| bind.action)));
        }
        found
    }

    /// Whether any value of these lines changes a router so it may show a
    /// component that was not showing ([`Self::grows_router`]).
    fn steps_grow_router(&self, component: usize, steps: &[Step], walk: &mut Prepared<Grows>) -> bool {
        let mut left: Vec<&Step> = steps.iter().collect(); // unmetered: charged as each is taken
        while let Some(step) = left.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            let mut grows = |expr: &out::Expr| self.grows_router(component, expr, walk);
            let found = match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => grows(value),
                Step::If { condition, then, otherwise, .. } => {
                    left.extend(self.meter.each(then.iter()));
                    left.extend(self.meter.each(otherwise.iter().flatten()));
                    grows(condition)
                }
                Step::Match { subject, cases, .. } => {
                    left.extend(self.meter.each(cases.iter().flat_map(|case| case.steps.iter())));
                    grows(subject)
                }
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => false,
                Step::Haptic { preset, intensity, .. } => {
                    grows(preset) || intensity.as_ref().is_some_and(|expr| grows(expr))
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => self.meter.each(arguments.iter()).any(|argument| grows(&argument.value)),
                Step::Action { arguments, .. } | Step::Prop { arguments, .. } => self.meter.each(arguments.iter()).any(|argument| grows(argument)),
            };
            if found {
                return true;
            }
        }
        false
    }

    /// What one path through these lines writes, refusing a state written
    /// twice on one path. `current` holds what the path has written so
    /// far. Gives each write these lines add.
    fn writes(
        &mut self,
        file: usize,
        component: usize,
        works: &[ActionWork],
        steps: &[Step],
        current: &mut HashMap<usize, ActionWrite>,
    ) -> Vec<ActionWrite> {
        let mut mine = Vec::new();
        for step in self.meter.each(steps) {
            match step {
                Step::Assign { span, state, .. } => self.write(
                    file,
                    component,
                    current,
                    ActionWrite { state: *state, at: *span, origin: None },
                    &mut mine,
                ),
                Step::Action { span, action, .. } => {
                    // Each state the action run writes: the product of the
                    // lines that run it and its writes, paid for one by one.
                    let callee = works.get(*action).map(|work| work.writes.as_slice()).unwrap_or_default();
                    for &entry in self.meter.each(callee) {
                        let origin = match entry.origin {
                            Some(inner) => WriteOrigin {
                                callee: *action,
                                leaf_action: inner.leaf_action,
                                assign_span: inner.assign_span,
                            },
                            None => WriteOrigin {
                                callee: *action,
                                leaf_action: *action,
                                assign_span: entry.at,
                            },
                        };
                        self.write(
                            file,
                            component,
                            current,
                            ActionWrite { state: entry.state, at: *span, origin: Some(origin) },
                            &mut mine,
                        );
                    }
                }
                Step::If { then, otherwise, .. } => {
                    let first = self.writes(file, component, works, then, current);
                    for entry in self.meter.each(&first) {
                        current.remove(&entry.state);
                    }
                    let second = match otherwise {
                        Some(otherwise) => self.writes(file, component, works, otherwise, current),
                        None => Vec::new(),
                    };
                    for entry in self.meter.each(&second) {
                        current.remove(&entry.state);
                    }
                    for &entry in self.meter.each(first.iter().chain(second.iter())) {
                        current.entry(entry.state).or_insert(entry);
                    }
                    self.meter.charge(first.len().saturating_add(second.len()));
                    mine.extend(first); // unmetered: charged above
                    mine.extend(second); // unmetered: charged above
                }
                Step::Match { cases, .. } => {
                    // Each case is a path of its own from what was written
                    // above the `match`; after it, any case's writes are.
                    let mut each = Vec::new();
                    for case in self.meter.each(cases) {
                        let one = self.writes(file, component, works, &case.steps, current);
                        for entry in self.meter.each(&one) {
                            current.remove(&entry.state);
                        }
                        each.push(one);
                    }
                    for &entry in self.meter.each(each.iter().flatten()) {
                        current.entry(entry.state).or_insert(entry);
                    }
                    mine.extend(self.meter.each(each.into_iter().flatten()));
                }
                Step::Request { .. }
                | Step::SendInto { .. }
                | Step::Clear { .. }
                | Step::Send { .. }
                | Step::Let { .. }
                | Step::Prop { .. }
                | Step::Refresh { .. }
                | Step::Fire { .. }
                | Step::Haptic { .. } => {}
            }
        }
        mine
    }

    fn write(
        &mut self,
        file: usize,
        component: usize,
        current: &mut HashMap<usize, ActionWrite>,
        written: ActionWrite,
        mine: &mut Vec<ActionWrite>,
    ) {
        let Some(&first) = current.get(&written.state) else {
            current.insert(written.state, written);
            mine.push(written);
            return;
        };
        let info = self.components.get(component);
        let name = info.and_then(|info| info.state_syntax.get(written.state)).map_or("", |state| state.name.text.as_str());
        let action_name = |idx: usize| -> &str {
            info.and_then(|info| info.action_syntax.get(idx)).map_or("", |action| action.name.text.as_str())
        };
        let message = match written.origin {
            Some(origin) => format!("`{name}` is written twice on one path: `{}` writes it too", action_name(origin.callee)),
            None => format!("`{name}` is written twice on one path through this action"),
        };
        let mut also = Vec::new();
        let first_note = match first.origin {
            Some(origin) => format!("`{name}` was first written here via `{}`", action_name(origin.callee)),
            None => format!("`{name}` was first written here"),
        };
        also.push(Seen { file, at: first.at, note: first_note });
        if let Some(origin) = first.origin
            && origin.assign_span != first.at
        {
            also.push(Seen {
                file,
                at: origin.assign_span,
                note: format!("`{}` writes `{name}` here", action_name(origin.leaf_action)),
            });
        }
        if let Some(origin) = written.origin
            && origin.assign_span != written.at
            && !also.iter().any(|seen| seen.at == origin.assign_span) // unmetered: at most two witness entries
        {
            also.push(Seen {
                file,
                at: origin.assign_span,
                note: format!("`{}` writes `{name}` here", action_name(origin.leaf_action)),
            });
        }
        self.raise(Raised {
            also,
            ..Raised::new(file, written.at, ids::ACTION_WRITTEN_TWICE, message, ids::ACTION_WRITTEN_TWICE.remedy())
        });
    }

    fn steps(&mut self, cx: &mut Cx<'a>, steps: &'a [syn::Step], work: &mut ActionWork) -> Vec<Step> {
        let (out, lets) = self.block(cx, steps, work);
        self.leave(cx, lets);
        out
    }

    /// The lines of one block, checked, and the names of its `let`s, which
    /// stay in reach until [`Self::leave`]: the steps beneath a send read
    /// them in their last line too.
    pub(super) fn block(&mut self, cx: &mut Cx<'a>, steps: &'a [syn::Step], work: &mut ActionWork) -> (Vec<Step>, Vec<&'a str>) {
        let mut out = Vec::new();
        // The `let`s of this block: each reaches the lines after it in the
        // block, and no further.
        let mut lets: Vec<&'a str> = Vec::new();
        for step in self.meter.each(steps) {
            // A line of steps beneath a send that is theirs alone.
            if matches!(cx.site(), Site::Steps(_)) {
                if let Some((kept, named)) = self.server_step(cx, step, work) {
                    lets.extend(named); // unmetered: charged by `server_step`
                    out.extend(kept); // unmetered: charged by `server_step`
                    continue;
                }
            }
            match step {
                syn::Step::Send { span, mutation, call, comments: _ } => {
                    if let Some(step) = self.send_into(cx, *span, mutation, call, work) {
                        out.push(step);
                    }
                    self.sets(cx, mutation, *span);
                }
                syn::Step::Let { span, name, is, value, comments: _ } => {
                    if let Some(step) = self.let_step(cx, *span, name, is.as_ref(), value) {
                        lets.push(name.text.as_str());
                        out.push(step);
                    }
                }
                syn::Step::Assign { span, name, value, comments: _ } => {
                    if let Some(step) = self.assign(cx, *span, name, value) {
                        out.push(step);
                    }
                    self.sets(cx, name, *span);
                }
                syn::Step::If { span, condition, then, otherwise, comments: _ } => {
                    let step = self.if_step(cx, *span, condition, then, otherwise.as_ref(), work);
                    out.push(step);
                }
                syn::Step::IfCase { span, head, then, otherwise, comments: _ } => {
                    let step = self.if_case_step(cx, *span, head, then, otherwise.as_ref(), work);
                    out.push(step);
                }
                syn::Step::Match { span, value, cases, broken, chooser, comments: _ } => {
                    if let Some(step) = self.step_match(cx, *span, value, cases, *broken, chooser, work) {
                        out.push(step);
                    }
                }
                syn::Step::Call { span, call, comments: _ } => {
                    if let Some(step) = self.line(cx, *span, call, work) {
                        out.push(step);
                    }
                }
                syn::Step::Refresh { span, read, comments: _ } => {
                    if !self.is_root(cx) {
                        self.outside_root(cx, *span, words::REFRESH);
                    } else if let Some(read) = self.asked_named(cx, read, words::REFRESH) {
                        out.push(Step::Refresh { span: *span, read });
                    }
                }
                syn::Step::Fire { span, trigger, comments: _ } => {
                    let declared = match cx.site() {
                        Site::Component(component) => self
                            .components
                            .get(component)
                            .filter(|info| !info.root)
                            .and_then(|info| info.animator_syntax)
                            .is_some_and(|anim| self.meter.each(&anim.triggers).any(|t| t.text == trigger.text)),
                        _ => false,
                    };
                    if declared {
                        out.push(Step::Fire { span: *span, trigger: trigger.text.clone() });
                    } else {
                        let message = format!(
                            "`{}` names no `{}` declared in this component's `{}`",
                            trigger.text,
                            words::TRIGGER,
                            words::ANIMATOR
                        );
                        self.refuse(cx.file(), trigger.span, ids::ANIMATOR_SETTING, message, ids::ANIMATOR_SETTING.remedy());
                    }
                }
                syn::Step::Haptic { span, preset, intensity, comments: _ } => {
                    if let Some(step) = self.haptic_step(cx, *span, preset, intensity.as_ref(), work) {
                        out.push(step);
                    }
                }
            }
        }
        (out, lets)
    }

    /// `if <condition>` inside an action or send steps.
    #[inline(never)]
    fn if_step(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        condition: &'a syn::Expr,
        then: &'a [syn::Step],
        otherwise: Option<&'a syn::Steps>,
        work: &mut ActionWork,
    ) -> Step {
        let condition_expr = self.condition(cx, condition, Condition::Step);
        let mut checked = Vec::new();
        checks(condition, &condition_expr, &mut checked);
        let outer = cx.checked.len();
        // The two arms never both run, so each starts from what
        // was set above this `if`, and a path either arm sets is
        // set for the lines after it.
        let above: Vec<Option<(Span, Span)>> = self.meter.each(&cx.checked).map(|checked| checked.set).collect();
        cx.checked.extend(self.meter.each(checked).map(|path| Checked { path, set: None }));
        let then = self.steps(cx, then, work);
        cx.checked.truncate(outer);
        let in_then: Vec<Option<(Span, Span)>> = self.meter.each(cx.checked.iter_mut().zip(above)).map(|(checked, above)| std::mem::replace(&mut checked.set, above)).collect();
        let otherwise = otherwise.map(|otherwise| self.steps(cx, &otherwise.steps, work));
        for (checked, in_then) in self.meter.each(cx.checked.iter_mut().zip(in_then)) {
            checked.set = in_then.or(checked.set);
        }
        Step::If { span, condition: condition_expr, then, otherwise }
    }

    /// `if case <pattern> = <expr>` inside an action or send steps: lowers to
    /// a two-arm `Step::Match` (`TaggedVariant` + `Else`) so single evaluation,
    /// payload extraction, write analysis, and server async cuts all reuse one path.
    #[inline(never)]
    fn if_case_step(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        head: &'a syn::IfCaseHead,
        then: &'a [syn::Step],
        otherwise: Option<&'a syn::Steps>,
        work: &mut ActionWork,
    ) -> Step {
        let checked_head = self.check_if_case_head(cx, head);
        let above: Vec<Option<(Span, Span)>> = self.meter.each(&cx.checked).map(|checked| checked.set).collect();
        let mut bindings = Vec::new();
        let mut field_indices = Vec::new();
        for (name, field_idx, ty) in self.meter.each(&checked_head.binders) {
            let slot_idx = cx.declare_case_slot(name.text.as_str(), ty.clone());
            let local = slot_idx.saturating_sub(cx.local_fields.len());
            bindings.push((local, ty.clone()));
            field_indices.push(*field_idx);
        }
        let then_steps = self.steps(cx, then, work);
        for _ in self.meter.each(0..bindings.len()) {
            cx.leave_case_slot();
        }
        let in_then: Vec<Option<(Span, Span)>> = self
            .meter
            .each(cx.checked.iter_mut().zip(above))
            .map(|(checked, above)| std::mem::replace(&mut checked.set, above))
            .collect();
        let else_steps = otherwise.map(|o| self.steps(cx, &o.steps, work));
        for (checked, in_then) in self.meter.each(cx.checked.iter_mut().zip(in_then)) {
            checked.set = in_then.or(checked.set);
        }
        if checked_head.refused {
            return Step::If { span, condition: super::poisoned(span), then: then_steps, otherwise: else_steps };
        }
        let alt = out::TaggedVariantAlt { variant: checked_head.variant, field_indices };
        Step::Match {
            span,
            subject: checked_head.subject,
            cases: vec![
                StepCase {
                    span,
                    pattern: out::Pattern::TaggedVariant { of: checked_head.of, alts: vec![alt] },
                    bindings,
                    steps: then_steps,
                },
                StepCase {
                    span: otherwise.map_or(span, |o| o.span),
                    pattern: out::Pattern::Else,
                    bindings: Vec::new(),
                    steps: else_steps.unwrap_or_default(),
                },
            ],
        }
    }

    /// `haptic <preset-expr> [intensity=<number-expr>]` inside an action.
    #[inline(never)]
    fn haptic_step(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        preset: &'a syn::Expr,
        intensity: Option<&'a syn::Expr>,
        work: &mut ActionWork,
    ) -> Option<Step> {
        let mut checked_preset = self.used(cx, preset, None, Use::Value);
        let synthesize_intensity = intensity.is_none();
        let mut default_intensity: Option<out::Expr> = None;
        match checked_preset.ty {
            Ty::Refused => {}
            Ty::Text => {
                default_intensity = self.resolve_haptic_preset_expr(cx.file(), &mut checked_preset, synthesize_intensity);
            }
            Ty::Enum(enum_id) => {
                self.check_haptic_enum(cx.file(), preset.span, enum_id);
            }
            _ => {
                self.fit(cx, &Ty::Text, &checked_preset, Some(preset), &Expected::by(Plain::HapticPreset));
            }
        }
        let checked_intensity = match intensity {
            Some(expr) => {
                let checked = self.value(cx, expr, &Ty::Number, Expected::by(Plain::HapticIntensity));
                if let Some(number) = haptic_number_literal(expr)
                    && (!number.is_finite() || !(0.0..=1.0).contains(&number))
                {
                    let message = format!("`intensity={number}` is outside `0` to `1`: haptic intensity must be between `0` and `1`");
                    self.refuse(cx.file(), expr.span, ids::HAPTIC_INTENSITY, message, ids::HAPTIC_INTENSITY.remedy());
                }
                Some(checked)
            }
            None => default_intensity,
        };
        work.client = true;
        work.core_needs.ui = true;
        Some(Step::Haptic { span, preset: checked_preset, intensity: checked_intensity })
    }

    /// Validates that every variant of an enum used as a haptic preset is one
    /// of the built-in haptic preset names.
    fn check_haptic_enum(&mut self, file: usize, span: Span, enum_id: out::EnumId) {
        let bad = self
            .enums
            .get(enum_id.written)
            .and_then(|info| self.meter.each(&info.members).find(|member| !words::HAPTIC_PRESETS.contains(&member.as_str())))
            .cloned();
        if let Some(member) = bad {
            let presets = words::HAPTIC_PRESETS.iter().map(|p| format!("`\"{p}\"`")).collect::<Vec<_>>().join(", "); // unmetered: fixed list of 11 built-in preset names
            let message = format!(
                "this enum includes `\"{member}\"`, which is not a built-in haptic preset: every variant must be one of {presets}"
            );
            self.refuse(file, span, ids::HAPTIC_PRESET, message, ids::HAPTIC_PRESET.remedy());
        }
    }

    /// Charges the work meter for cloning `root` before allocating a copy of a
    /// conditional branch condition or match subject.
    fn charge_expr_clone(&self, root: &out::Expr) -> bool {
        let mut left = vec![root];
        while let Some(expr) = left.pop() { // unmetered: each turn charges a unit
            if !self.meter.charge(1) {
                return false;
            }
            if let out::ExprKind::Text(ref text) = expr.kind
                && !self.meter.charge(text.len())
            {
                return false;
            }
            expr.each_part(&mut |part| left.push(part));
        }
        true
    }

    /// Recursively resolves top-level `haptic` preset aliases across literal
    /// result leaves (`Text`, `If`, `Match`, `As`) of an action's `haptic`
    /// preset expression. Rewrites alias leaves to their underlying built-in
    /// preset strings and refuses invalid literal leaves or multi-pulse
    /// patterns with `haptic.preset`.
    ///
    /// When `synthesize_intensity` is `true` and at least one branch alias
    /// declares a default intensity, synthesizes a matching `Ty::Number`
    /// expression (defaulting branches without a declared intensity to `1.0`).
    fn resolve_haptic_preset_expr(
        &mut self,
        file: usize,
        expr: &mut out::Expr,
        synthesize_intensity: bool,
    ) -> Option<out::Expr> {
        if !self.meter.charge(1) {
            return None;
        }
        let span = expr.span;
        match &mut expr.kind {
            out::ExprKind::Text(lit) => {
                let (resolved_preset, resolved_default) = self.resolve_haptic_preset(file, span, lit.as_str())?;
                *lit = resolved_preset;
                if synthesize_intensity {
                    resolved_default.map(|val| out::Expr {
                        span,
                        ty: Ty::Number,
                        kind: out::ExprKind::Number(val),
                    })
                } else {
                    None
                }
            }
            out::ExprKind::If { condition, then, otherwise } => {
                let then_int = self.resolve_haptic_preset_expr(file, then, synthesize_intensity);
                let else_int = self.resolve_haptic_preset_expr(file, otherwise, synthesize_intensity);
                if !synthesize_intensity || (then_int.is_none() && else_int.is_none()) {
                    return None;
                }
                if !self.charge_expr_clone(condition) {
                    return None;
                }
                let default_num = |branch_span: Span| out::Expr {
                    span: branch_span,
                    ty: Ty::Number,
                    kind: out::ExprKind::Number(1.0),
                };
                Some(out::Expr {
                    span,
                    ty: Ty::Number,
                    kind: out::ExprKind::If {
                        condition: Box::new((**condition).clone()),
                        then: Box::new(then_int.unwrap_or_else(|| default_num(then.span))),
                        otherwise: Box::new(else_int.unwrap_or_else(|| default_num(otherwise.span))),
                    },
                })
            }
            out::ExprKind::Match { value, cases } => {
                let mut branch_ints: Vec<Option<out::Expr>> = Vec::new();
                let mut any_default = false;
                for idx in self.meter.each(0..cases.len()) {
                    let Some(case) = cases.get_mut(idx) else { break };
                    let resolved = self.resolve_haptic_preset_expr(file, &mut case.value, synthesize_intensity);
                    if resolved.is_some() {
                        any_default = true;
                    }
                    branch_ints.push(resolved);
                }
                if !synthesize_intensity || !any_default || self.meter.out() {
                    return None;
                }
                if !self.charge_expr_clone(value) || !self.meter.charge(cases.len()) {
                    return None;
                }
                let mut int_cases = Vec::new();
                for (case, branch_int) in self.meter.each(cases.iter().zip(branch_ints)) {
                    let case_value = branch_int.unwrap_or(out::Expr {
                        span: case.value.span,
                        ty: Ty::Number,
                        kind: out::ExprKind::Number(1.0),
                    });
                    int_cases.push(out::Case {
                        span: case.span,
                        pattern: case.pattern.clone(),
                        value: case_value,
                        declares: case.declares,
                        bindings: case.bindings.clone(),
                    });
                }
                Some(out::Expr {
                    span,
                    ty: Ty::Number,
                    kind: out::ExprKind::Match {
                        value: Box::new((**value).clone()),
                        cases: int_cases,
                    },
                })
            }
            out::ExprKind::As(inner) => {
                if let Ty::Enum(enum_id) = inner.ty {
                    self.check_haptic_enum(file, inner.span, enum_id);
                    None
                } else {
                    self.resolve_haptic_preset_expr(file, inner, synthesize_intensity)
                }
            }
            _ => None,
        }
    }

    /// `match` as a line, and its cases: the value matched and each case's
    /// pattern by the one check of a `match` ([`Checker::cases`]), then
    /// each case's lines, where `case some(v)` declares `v`. No two cases
    /// run, so each starts from what was set
    /// above the `match`, and a path any case sets is set for the lines
    /// after it, as for the two arms of an `if`. A `match` one of whose
    /// cases the reader refused (`broken`) is not refused for a case left
    /// out. A `match` on a value that is never `none` is refused once its
    /// cases' lines are checked ([`Checker::by_value`]).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn step_match(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        value: &'a syn::Expr,
        cases: &'a [syn::StepCase],
        broken: bool,
        chooser: &'a syn::Chooser,
        work: &mut ActionWork,
    ) -> Option<Step> {
        // unmetered: one for each case, which `cases` charges as it decides it
        let heads: Vec<CaseAt<'a>> = cases.iter().map(|case| CaseAt { at: case.at, pattern: &case.pattern, sets: Some(&case.steps), asks: None }).collect();
        let decided = self.cases(cx, value, &heads, chooser, Place::Lines);
        // What was refused before the cases' lines, so a `match` on a value
        // that is never `none` is given its edit only when they are refused
        // nothing.
        let before = self.refusals.len();
        let above: Vec<Option<(Span, Span)>> = self.meter.each(&cx.checked).map(|checked| checked.set).collect();
        let mut set: Vec<Option<(Span, Span)>> = vec![None; above.len()]; // unmetered: one for each path above, charged as `above` was
        let mut out = Vec::new();
        for (index, (case, pattern)) in self.meter.each(cases.iter().zip(decided.patterns.iter()).enumerate()) {
            for (checked, above) in self.meter.each(cx.checked.iter_mut().zip(&above)) {
                checked.set = *above;
            }
            // The slot(s) `case some(v)` or tagged-enum payload patterns declare,
            // in reach in this arm's lines.
            let mut bindings = Vec::new();
            let steps = if decided.tagged_enum.is_some() {
                if let Some(arm_binds) = decided.arm_bindings.get(index) {
                    for (name, ty) in self.meter.each(arm_binds) {
                        let slot_idx = cx.declare_case_slot(name.text.as_str(), ty.clone());
                        let local = slot_idx.saturating_sub(cx.local_fields.len());
                        bindings.push((local, ty.clone()));
                    }
                }
                let steps = self.steps(cx, &case.steps, work);
                for _ in self.meter.each(0..bindings.len()) {
                    cx.leave_case_slot();
                }
                steps
            } else {
                let declared = self.matched_local(&decided, index, &case.pattern, value);
                let slot = declared.map(|(name, matched)| self.case_slot(cx, &case.pattern, name, matched));
                let mut steps = self.steps(cx, &case.steps, work);
                if let Some(slot) = slot {
                    cx.leave_case_slot();
                    if let Some(slot) = slot {
                        steps.insert(0, slot);
                    }
                }
                steps
            };
            for (kept, checked) in self.meter.each(set.iter_mut().zip(&cx.checked)) {
                *kept = kept.or(checked.set);
            }
            out.push(StepCase { span: case.span, pattern: pattern.clone(), bindings, steps });
        }
        for (checked, (set, above)) in self.meter.each(cx.checked.iter_mut().zip(set.into_iter().zip(above))) {
            checked.set = set.or(above);
        }
        if decided.by_value {
            let fits = !broken && self.refusals.len() == before;
            self.by_value(cx.file(), chooser, &decided, Place::Lines, fits);
        } else if !broken {
            self.exhaustive(cx, span, &decided);
        }
        if decided.some_first {
            out.reverse();
        }
        Some(Step::Match { span, subject: decided.subject, cases: out })
    }

    /// The name `name` a `case some(v)`, `pattern`, of lines gives: a slot
    /// declared as `let v = ` the value matched at the top of the case
    /// would be ([`Cx::declare_case_slot`]), with the value matched read
    /// as the case reads it, known not to be `none`. A line of the case
    /// that writes what was matched leaves the slot as it was. The `let`
    /// to write at the top of the case's lines, none when the value
    /// matched was refused.
    fn case_slot(&mut self, cx: &mut Cx<'a>, pattern: &'a syn::Pattern, name: &'a str, matched: Matched<'a>) -> Option<Step> {
        if matched.refused {
            cx.declare_case_slot(name, poison());
            return None;
        }
        let value = super::expr::known_some(self.used(cx, matched.subject, None, Use::Kept));
        let ty = value.ty.clone();
        let index = cx.declare_case_slot(name, ty.clone());
        let span = match pattern {
            syn::Pattern::Some(written) => written.span,
            _ => matched.subject.span,
        };
        Some(Step::Let { span, local: index.saturating_sub(cx.local_fields.len()), value, ty })
    }

    /// The `let`s of a block go out of reach.
    pub(super) fn leave(&mut self, cx: &mut Cx<'a>, lets: Vec<&'a str>) {
        for name in self.meter.each(lets) {
            cx.locals.remove(name);
        }
    }

    /// `let name = value`: a value of the action's own, read by the lines
    /// after it in its block. Its name is new to the action: no value it
    /// receives, no `let` in reach, no member of the component and nothing
    /// declared at the top of the file or brought in has it. So a name a
    /// guard above has made known to be given never comes to read a
    /// `let`'s value, which may be `none`. A type written after its name,
    /// which only steps read, is the type its value is held to, as a
    /// state's is.
    fn let_step(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a syn::Name, is: Option<&'a syn::Type>, value: &'a syn::Expr) -> Option<Step> {
        let text = name.text.as_str();
        self.not_reserved(cx.file(), name, super::names::Declares::Value);
        let written = is.map(|is| self.held_type(cx, is));
        let value = match &written {
            Some(ty) => {
                let file = cx.file();
                self.value_used(cx, value, ty, Use::Kept, Expected::declared(Set::State, file, name))
            }
            None => self.used(cx, value, None, Use::Kept),
        };
        if !self.let_name_free(cx, name) {
            return None;
        }
        // An action's `let`s follow the values it receives among its
        // locals ([`out::Read::Let`]).
        let index = cx.local_types.len();
        let local = index.saturating_sub(cx.local_fields.len());
        let ty = written.unwrap_or_else(|| value.ty.clone());
        cx.local_types.push(ty.clone());
        cx.locals.insert(text, index);
        Some(Step::Let { span, local, value, ty })
    }

    /// Whether a `let`'s name is new where it is written, refusing it
    /// otherwise: no value received, no `let` or name a `case some(v)`
    /// gives in reach, no member of the component and nothing declared at
    /// the top of the file or brought in has it.
    pub(super) fn let_name_free(&mut self, cx: &Cx<'a>, name: &'a syn::Name) -> bool {
        self.name_free(cx, name, Declared::Let)
    }

    /// Whether a name a `for` in a view gives its item or its index, `what`,
    /// is new where it is written, by the rule a `let`'s name goes through
    /// ([`Self::let_name_free`]), refusing it otherwise.
    pub(super) fn row_name_free(&mut self, cx: &Cx<'a>, name: &'a syn::Name, what: &str) -> bool {
        self.name_free(cx, name, Declared::Row(what))
    }

    /// Whether the name a `case some(v)` gives what the option it takes
    /// apart holds may be declared: always, as it hides for its case
    /// whatever else in reach has it ([`Declared::Case`]).
    pub(super) fn case_name_free(&mut self, cx: &Cx<'a>, name: &'a syn::Name) -> bool {
        self.name_free(cx, name, Declared::Case)
    }

    /// The one rule of a name a line gives a value of its own, `declared`:
    /// new where it is written, else refused with the remedy of its place;
    /// but the name a `case some(v)` gives may hide another.
    fn name_free(&mut self, cx: &Cx<'a>, name: &'a syn::Name, declared: Declared<'_>) -> bool {
        let text = name.text.as_str();
        let member = cx.component().and_then(|component| self.components.get(component)).is_some_and(|info| info.members.contains_key(text));
        let top = matches!(self.find(cx, text, Space::Value), Found::Item(item) if item != Item::Broken);
        if cx.locals.contains_key(text) || member || top {
            let fix = match declared {
                Declared::Case => return true,
                Declared::Let => Remedy::written(Written::LetTwice, format!("Give this `{}` a name nothing in reach has, such as `new_{text}`.", words::LET)),
                Declared::Row(what) => {
                    Remedy::written(Written::RowNameTwice, format!("Give the `{}`'s {what} a name nothing in reach has, such as `new_{text}`.", words::FOR))
                }
            };
            let message = format!("`{text}` already names something in reach here");
            self.refuse(cx.file(), name.span, ids::NAME_DECLARED_TWICE, message, fix);
            return false;
        }
        true
    }

    /// `send name = call(…)`: a send with an answer type, its answer
    /// landing in a mutation of the root. Only the root sends.
    fn send_into(&mut self, cx: &mut Cx<'a>, span: Span, mutation: &'a syn::Name, call: &'a syn::Expr, work: &mut ActionWork) -> Option<Step> {
        if !self.is_root(cx) {
            self.outside_root(cx, mutation.span, words::SEND);
            return None;
        }
        let target = self.mutation_named(cx, mutation, |_, name, found| mutation_verdict(name, found));
        let (name, name_span, arguments): (&'a str, Span, &'a [syn::Argument]) = match &call.kind {
            syn::ExprKind::Name(name) => (name.as_str(), call.span, &[]),
            syn::ExprKind::Call { name, arguments } => (name.text.as_str(), name.span, arguments.as_slice()),
            _ => {
                let message = format!("expected a call of a send with an answer type after `{} {} =`, such as `ping()`", words::SEND, mutation.text);
                self.refuse(cx.file(), call.span, ids::LINE_NOT_A_CALL, message, ids::LINE_NOT_A_CALL.remedy());
                return None;
            }
        };
        let found = self.find(cx, name, Space::Value);
        let verdict = self.sent_into_verdict(call.span, name, found, &mutation.text);
        if self.refuse_verdict(cx, name_span, name, found, verdict) {
            return None;
        }
        let declared = match found {
            Found::Item(Item::Extern(declared)) => {
                self.record_ref(
                    cx.file(),
                    name_span,
                    crate::refs::SymbolId::Extern(ExternId(declared)),
                    crate::refs::RefKind::Call,
                    Some(name),
                );
                declared
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), name, || crate::foreign::name(name, name_span, first_name(arguments))) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(cx, Takes::Extern, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.sent_into_verdict(call.span, near, found, &mutation.text);
                self.unknown_name(cx, name_span, name, &[Reads::Name(Takes::Extern)], answer, verdict, |_| None);
                return None;
            }
            _ => return None,
        };
        let given: Vec<&'a syn::Argument> = self.meter.each(arguments.iter()).collect();
        let bound = self.arguments(cx, span, Callee::Extern(declared), &given);
        let Some(info) = self.externs.get(declared) else { return None };
        let place = info.place;
        let answer = info.answer.clone().unwrap_or_else(poison);
        match place {
            Side::Client | Side::Web => work.client = true,
            Side::Server => {
                work.server = true;
                work.reaches_server = true;
            }
        }
        if let Some(needs) = &info.needs {
            work.core_needs.merge(crate::capabilities::CoreNeeds::from_declared(needs));
            self.resolve_call_domain_needs(needs, &info.signature.parameters, &bound.arguments, &mut work.domain_needs);
        } else {
            match place {
                Side::Client | Side::Web => work.core_needs.client = true,
                Side::Server => work.core_needs.server = true,
            }
        }
        let mutation_index = target?;
        let root = self.components.get(self.root);
        let held = root.and_then(|info| info.mutations.get(mutation_index));
        let ty = held.map_or_else(poison, |held| held.ty.clone());
        let then = held.and_then(|held| held.then);
        let else_action = held.and_then(|held| held.else_action);
        if !is_poison(&ty) && !is_poison(&answer) && fits(&ty, &answer) != Fit::Yes {
            let message = format!("`{name}` answers {}, and `{}` holds {}", self.show(&answer), mutation.text, self.show(&ty));
            self.refuse(cx.file(), call.span, ids::MUTATION_TYPE, message, ids::MUTATION_TYPE.remedy());
        }
        if let Some(then) = then {
            work.edges.push(Edge { to: then, at: span });
            work.binds.push(BindAt { action: then });
        }
        if let Some(else_action) = else_action {
            work.edges.push(Edge { to: else_action, at: span });
            work.binds.push(BindAt { action: else_action });
        }
        Some(Step::SendInto { span, mutation: mutation_index, ext: ExternId(declared), arguments: bound.arguments })
    }

    /// What `send mutation = name(…)`, the call at `at`, gives `name`,
    /// where the resolver finds `found` ([`Verdict`]): a send with an
    /// answer type is sent; a source is `source.sent`; a send with no
    /// answer type is `mutation.type`; a name of another kind is refused
    /// for what it is.
    fn sent_into_verdict(&self, at: Span, name: &str, found: Found, mutation: &str) -> Verdict {
        match found {
            Found::Item(Item::Extern(declared)) if self.is_source(declared) => Verdict::Refused(source_sent_said(at, name)),
            Found::Nothing | Found::Item(Item::Extern(_) | Item::Broken) => Verdict::Takes,
            Found::Item(Item::Send(_)) => Verdict::Refused(Said {
                at,
                kind: ids::MUTATION_TYPE,
                message: format!("`{name}` has no answer type, so no answer lands in `{mutation}`"),
                fix: ids::MUTATION_TYPE.remedy(),
            }),
            _ => Verdict::Role(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: ", and what is sent into a mutation is a send with an answer type".to_string(),
                fix: Remedy::written(Written::SendNotAnswered, format!("Send into `{mutation}` with a send declared `{} {name}(…): Answer  {} {}` (or `{} {}`) in reach.", words::SEND, words::NEEDS, words::CLIENT, words::NEEDS, words::SERVER)),
            }),
        }
    }

    /// The mutation of the root `name` names, refusing anything else.
    /// `verdict` is what the place gives a name it finds there
    /// ([`Verdict`]), [`mutation_verdict`] where a mutation alone is named.
    pub(super) fn mutation_named(&mut self, cx: &Cx<'a>, name: &syn::Name, verdict: impl Fn(&Self, &str, Found) -> Verdict) -> Option<usize> {
        let text = name.text.as_str();
        let found = self.find(cx, text, Space::Value);
        if self.refuse_verdict(cx, name.span, text, found, verdict(self, text, found)) {
            return None;
        }
        match found {
            Found::Member(Member::Mutation(mutation)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name.span,
                        crate::refs::SymbolId::Mutation { component: ComponentId(comp_idx), index: mutation },
                        crate::refs::RefKind::Write,
                        Some(text),
                    );
                }
                Some(mutation)
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), text, || crate::foreign::name(text, name.span, None)) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{text}`"), checker.unknown_remedy(cx, Takes::Pending, text))
                };
                self.unknown_name(cx, name.span, text, &[Reads::Name(Takes::Pending)], answer, &verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// Whether a declaration among the sends is a `source`.
    pub(super) fn is_source(&self, declared: usize) -> bool {
        self.externs.get(declared).is_some_and(|info| info.source)
    }

    /// `source.sent`: a source is asked by a resource, never sent.

    /// The resource of the root that asks a source, named by `refresh` or
    /// by a mutation's `refreshes`, the `word` written. A count is refused
    /// there (`count.not_asked`).
    pub(super) fn asked_named(&mut self, cx: &Cx<'a>, name: &syn::Name, word: &str) -> Option<usize> {
        let text = name.text.as_str();
        let found = self.find(cx, text, Space::Value);
        let verdict = self.asked_verdict(cx, name.span, text, found, word);
        if self.refuse_verdict(cx, name.span, text, found, verdict) {
            return None;
        }
        match found {
            Found::Member(Member::Read(read)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name.span,
                        crate::refs::SymbolId::Resource { component: ComponentId(comp_idx), index: read },
                        crate::refs::RefKind::Write,
                        Some(text),
                    );
                }
                Some(read)
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), text, || crate::foreign::name(text, name.span, None)) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{text}`"), checker.unknown_remedy(cx, Takes::Asked, text))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.asked_verdict(cx, name.span, near, found, word);
                self.unknown_name(cx, name.span, text, &[Reads::Name(Takes::Asked)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What a place that names a resource of the root that asks a source,
    /// after `word` (`refresh`, `refreshes`), gives `name` at `at`, where
    /// the resolver finds `found` ([`Verdict`]): such a resource is taken;
    /// a count is `count.not_asked`, as nothing asks a count again; a name
    /// of another kind is refused for what it is.
    fn asked_verdict(&self, cx: &Cx<'a>, at: Span, name: &str, found: Found, word: &str) -> Verdict {
        match found {
            Found::Member(Member::Read(read)) if cx.component().is_some_and(|component| self.is_count_read(component, read)) => Verdict::Refused(Said {
                at,
                kind: ids::COUNT_NOT_ASKED,
                message: format!("`{name}` is a count, and nothing asks a count again: the next step reads the number with this action's tracks in it"),
                fix: Remedy::written(Written::CountAskedAgain, format!(
                    "Remove `{word} {name}`. Read `{name}` in a later step, or act on it in a task: `{} enough  {} {name} >= 3`.",
                    words::TASK,
                    words::WHEN
                )),
            }),
            Found::Nothing | Found::Member(Member::Read(_)) | Found::Item(Item::Broken) => Verdict::Takes,
            _ => Verdict::Role(Role {
                kind: ids::NAME_WRONG_ROLE,
                does: format!(", and what is refreshed is a `{}` of the root that asks a source", words::RESOURCE),
                fix: Remedy::written(Written::NotAsked, format!("Name a resource of the root that asks a source here, or declare one: `{} {name} = check(name=name)`.", words::RESOURCE)),
            }),
        }
    }

    /// How many values an action of `component` receives. Its receives are
    /// read one at a time ([`Self::receive`]), never copied whole for each
    /// line, bind or row that names it.
    pub(super) fn receive_count(&self, component: Option<usize>, action: usize) -> usize {
        component.and_then(|component| self.components.get(component)).and_then(|info| info.receives.get(action)).map_or(0, Vec::len)
    }

    /// The type of the `index`th value an action of `component` receives.
    pub(super) fn receive(&self, component: Option<usize>, action: usize, index: usize) -> Ty {
        component
            .and_then(|component| self.components.get(component))
            .and_then(|info| info.receives.get(action))
            .and_then(|fields| fields.get(index))
            .map_or_else(poison, |field| field.ty.clone())
    }

    fn is_root(&self, cx: &Cx<'a>) -> bool {
        cx.component().and_then(|component| self.components.get(component)).is_some_and(|info| info.root)
    }

    /// `name = value`: only a state of the action's own component.
    fn assign(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a syn::Name, value: &'a syn::Expr) -> Option<Step> {
        let text = name.text.as_str();
        let found = self.find(cx, text, Space::Value);
        // A value the action receives that hides a state of the same name
        // is said with both declarations.
        if let Found::Local(local) = found
            && local < cx.received()
            && self.hidden_state(cx, text).is_some()
        {
            self.hides_state(cx, name, local);
            return None;
        }
        let clears = matches!(value.kind, syn::ExprKind::None);
        let verdict = self.assign_verdict(cx, name.span, text, found, clears);
        if self.refuse_verdict(cx, name.span, text, found, verdict) {
            return None;
        }
        match found {
            Found::Member(Member::State(state)) if cx.component().is_some_and(|component| self.is_router_state(component, state)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name.span,
                        crate::refs::SymbolId::State { component: ComponentId(comp_idx), index: state },
                        crate::refs::RefKind::Write,
                        Some(text),
                    );
                }
                self.router_assign(cx, span, state, value)
            }
            Found::Nothing if !self.is_root(cx) && self.router_outside_root(cx, name, value) => None,
            Found::Member(Member::State(state)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name.span,
                        crate::refs::SymbolId::State { component: ComponentId(comp_idx), index: state },
                        crate::refs::RefKind::Write,
                        Some(text),
                    );
                }
                let info = cx.component().and_then(|component| self.components.get(component));
                let ty = info.and_then(|info| info.state_types.get(state)).cloned().flatten().unwrap_or_else(poison);
                let declared = info.and_then(|info| Some((info.file, info.state_syntax.get(state).copied()?)));
                let expected = match declared {
                    Some((file, syntax)) => Expected::declared(Set::State, file, &syntax.name),
                    None => Expected::by(Plain::Refused),
                };
                let value = self.value(cx, value, &ty, expected);
                Some(Step::Assign { span, state, value })
            }
            Found::Member(Member::Mutation(mutation)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name.span,
                        crate::refs::SymbolId::Mutation { component: ComponentId(comp_idx), index: mutation },
                        crate::refs::RefKind::Write,
                        Some(text),
                    );
                }
                Some(Step::Clear { span, mutation })
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), text, || crate::foreign::name(text, name.span, None)) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{text}`"), checker.unknown_remedy(cx, Takes::State, text))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.assign_verdict(cx, name.span, near, found, clears);
                self.unknown_name(cx, name.span, text, &[Reads::Name(Takes::State)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What `name = value`, the name at `at`, gives `name`, where the
    /// resolver finds `found` ([`Verdict`]), `clears` when the value is
    /// `none`: a state of the action's own component is set; a mutation is
    /// cleared, and refused anything else; a value the action receives
    /// that hides a state of the same name is `name.hides_state`; anything
    /// else, a `case some(v)`'s name that hides one among them, is
    /// `action.not_state`.
    fn assign_verdict(&self, cx: &Cx<'a>, at: Span, name: &str, found: Found, clears: bool) -> Verdict {
        match found {
            Found::Member(Member::State(_)) | Found::Item(Item::Broken) => Verdict::Takes,
            Found::Member(Member::Mutation(_)) if clears => Verdict::Takes,
            Found::Member(Member::Mutation(_)) => Verdict::Refused(Said {
                at,
                kind: ids::ACTION_NOT_STATE,
                message: format!("`{name}` is a mutation: an answer lands in it, and a line only clears it"),
                fix: Remedy::one_of(Written::SetMutation, "", &[format!("send into it with `{} {name} = call(…)`", words::SEND), format!("clear it with `{name} = {}`", words::NONE)], "."),
            }),
            Found::Nothing if self.word(cx, name).is_none() => Verdict::Takes,
            Found::Local(local) if local < cx.received() && self.hidden_state(cx, name).is_some() => Verdict::Refused(hides_state_said(at, name)),
            found => Verdict::Refused(Said {
                at,
                kind: ids::ACTION_NOT_STATE,
                message: format!("`{name}` is {}, and an action writes only a state of its own component", self.named(cx, name, found)),
                fix: ids::ACTION_NOT_STATE.remedy(),
            }),
        }
    }

    /// The state of `cx`'s component named `text`, where a value of the
    /// same name hides it: its file and its declaration.
    fn hidden_state(&self, cx: &Cx<'a>, text: &str) -> Option<(usize, &'a syn::State)> {
        let info = cx.component().and_then(|component| self.components.get(component))?;
        match info.members.get(text) {
            Some(Member::State(state)) => Some((info.file, *info.state_syntax.get(*state)?)),
            _ => None,
        }
    }

    /// Refuses a line of an action that writes `name`, which reaches the
    /// value the action receives at `local`, where a state of the same
    /// name is hidden behind it (`name.hides_state`): the line meant the
    /// state, which it cannot reach by that name. Both declarations are
    /// named. No edit: the value's new name has to reach every line that
    /// reads it, and renaming only where it is declared would make this
    /// line write the state with itself.
    fn hides_state(&mut self, cx: &Cx<'a>, name: &syn::Name, local: usize) {
        let text = name.text.as_str();
        let mut also = Vec::new();
        if let Some(field) = cx.local_fields.get(local) {
            also.push(Seen { file: cx.file(), at: field.name.span, note: format!("`{text}` is declared here, a value this action receives") });
        }
        if let Some((file, state)) = self.hidden_state(cx, text) {
            also.push(Seen { file, at: state.name.span, note: format!("`{text}` is declared here, a state, hidden by the value") });
        }
        let said = hides_state_said(name.span, text);
        self.raise(Raised { also, ..Raised::new(cx.file(), said.at, said.kind, said.message, said.fix) });
    }

    /// A line that runs something: an action, an action prop, a send, or
    /// a request.
    fn line(&mut self, cx: &mut Cx<'a>, span: Span, call: &'a syn::Expr, work: &mut ActionWork) -> Option<Step> {
        let (name, name_span, arguments): (&'a str, Span, &'a [syn::Argument]) = match &call.kind {
            syn::ExprKind::Name(name) => (name.as_str(), call.span, &[]),
            syn::ExprKind::Call { name, arguments } => (name.text.as_str(), name.span, arguments.as_slice()),
            _ if matches!(cx.site(), Site::Steps(_)) => {
                self.steps_value_alone(cx, call.span, "this line is a value");
                return None;
            }
            _ => {
                let message = "expected an action's name or a call, such as `nav = back(nav)` or `finish()`".to_string();
                self.refuse(cx.file(), call.span, ids::LINE_NOT_A_CALL, message, ids::LINE_NOT_A_CALL.remedy());
                return None;
            }
        };
        let root = self.is_root(cx);
        let in_steps = matches!(cx.site(), Site::Steps(_));
        if self.router_line(cx, call) {
            return None;
        }
        // A request is a word, matched as one; any other name is what the
        // resolver finds.
        if let Some(word) = self.word(cx, name) {
            if !word.is_request() && in_steps {
                self.steps_value_alone(cx, name_span, &format!("`{name}` is {}", word.what()));
                return None;
            }
            if !word.is_request() {
                let message = format!("`{name}` is {}, and a line runs an action", word.what());
                let fix = Remedy::written(Written::LineWord, format!("Run an action of this component on this line; `{name}` is a word of Nux."));
                self.refuse(cx.file(), name_span, ids::NAME_WRONG_ROLE, message, fix);
                return None;
            }
            if in_steps {
                self.steps_reach(cx, name_span, &format!("`{name}`, which changes what the person sees,"));
                return None;
            }
            if !root {
                self.outside_root(cx, name_span, name);
                return None;
            }
            let request = self.request(cx, call, word)?;
            return Some(Step::Request { span, request });
        }
        let found = self.find(cx, name, Space::Value);
        let verdict = self.line_verdict(cx, name, name_span, call.span, found);
        if self.refuse_verdict(cx, name_span, name, found, verdict) {
            return None;
        }
        match found {
            Found::Member(Member::Action(action)) => {
                let component = cx.component();
                if let Some(comp_idx) = component {
                    self.record_ref(
                        cx.file(),
                        name_span,
                        crate::refs::SymbolId::Action { component: ComponentId(comp_idx), index: action },
                        crate::refs::RefKind::Call,
                        Some(name),
                    );
                }
                let count = self.receive_count(component, action);
                let arguments = self.in_order(cx, span, name, arguments, count, move |checker: &Self, index| {
                    (checker.receive(component, action, index), checker.receives_why(component, action, index))
                });
                work.edges.push(Edge { to: action, at: span });
                work.lines.push(action);
                Some(Step::Action { span, action, arguments })
            }
            Found::Member(Member::Prop(prop)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name_span,
                        crate::refs::SymbolId::Prop { component: ComponentId(comp_idx), index: prop },
                        crate::refs::RefKind::Call,
                        Some(name),
                    );
                }
                let takes = self.prop_takes(cx, name, name_span, prop)?;
                let count = takes.len();
                let expected = self.action_prop_why(cx.component(), prop);
                let arguments = self.in_order(cx, span, name, arguments, count, move |_: &Self, index| {
                    (takes.get(index).cloned().unwrap_or_else(poison), expected)
                });
                Some(Step::Prop { span, prop, arguments })
            }
            Found::Item(Item::Send(send)) => {
                self.record_ref(
                    cx.file(),
                    name_span,
                    crate::refs::SymbolId::Send(SendId(send)),
                    crate::refs::RefKind::Call,
                    Some(name),
                );
                if !self.submitted(cx, send, call.span, arguments) {
                    return None;
                }
                if !self.audio_send_shape_check(cx, send, arguments) {
                    return None;
                }
                let arguments: Vec<&'a syn::Argument> = self.meter.each(arguments.iter()).collect();
                let bound = self.arguments(cx, span, Callee::Send(send), &arguments);
                if let Some(info) = self.sends.get(send) {
                    match info.place {
                        Side::Client | Side::Web => work.client = true,
                        Side::Server => work.reaches_server = true,
                    }
                    if let Some(needs) = &info.needs {
                        work.core_needs.merge(crate::capabilities::CoreNeeds::from_declared(needs));
                        self.resolve_call_domain_needs(needs, &info.signature.parameters, &bound.arguments, &mut work.domain_needs);
                    } else {
                        match info.place {
                            Side::Client | Side::Web => work.core_needs.client = true,
                            Side::Server => work.core_needs.server = true,
                        }
                    }
                } else {
                    work.reaches_server = true;
                }
                Some(Step::Send { span, send: SendId(send), arguments: bound.arguments })
            }
            Found::Item(Item::Broken) if name == words::GOAL && self.has_segment_argument(arguments) => {
                let message = "segment goals are not supported: a goal measures an event".to_string();
                self.refuse(cx.file(), call.span, ids::GOAL_SEGMENT, message, ids::GOAL_SEGMENT.remedy());
                None
            }
            Found::Nothing if name == words::GOAL => {
                if self.has_segment_argument(arguments) {
                    let message = "segment goals are not supported: a goal measures an event".to_string();
                    self.refuse(cx.file(), call.span, ids::GOAL_SEGMENT, message, ids::GOAL_SEGMENT.remedy());
                } else {
                    let message = format!(
                        "`{}(...)` was removed: write `{} \"$purchase_completed\" {} 14d` at the top of the root file instead",
                        words::GOAL,
                        words::GOAL,
                        words::WITHIN
                    );
                    self.refuse(cx.file(), call.span, ids::GOAL_REMOVED, message, ids::GOAL_REMOVED.remedy());
                }
                None
            }
            Found::Nothing if name == words::ONCE => {
                self.once_inside(cx, name_span);
                None
            }
            Found::Nothing => {
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), name, || crate::foreign::name(name, name_span, first_name(arguments))) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(cx, Takes::Line, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.line_verdict(cx, near, name_span, call.span, found);
                self.unknown_name(cx, name_span, name, &[Reads::Name(Takes::Line)], answer, verdict, |_| None);
                None
            }
            _ => None,
        }
    }

    /// What a line of an action at `cx`, its name at `named` and its call
    /// at `at`, gives `name`, where the resolver finds `found`
    /// ([`Verdict`]). In steps, what is out of their reach and a call whose
    /// answer a line of its own holds nowhere are the steps' own refusals
    /// ([`Self::steps_read_said`], [`Self::steps_call_said`]), and a value
    /// alone is `steps.unused`. An action is run; an action prop is run
    /// when it holds an action; a send with no answer type is sent, by the
    /// root alone outside steps; a source is `source.sent`; a send with an
    /// answer type is `send.no_mutation`; a name of another kind is refused
    /// for what it is.
    fn line_verdict(&self, cx: &Cx<'a>, name: &str, named: Span, at: Span, found: Found) -> Verdict {
        let in_steps = matches!(cx.site(), Site::Steps(_));
        let root = self.is_root(cx);
        if in_steps
            && !matches!(found, Found::Item(Item::Send(_)))
            && let Some(said) = self.steps_read_said(named, name, found).or_else(|| self.steps_call_said(at, name, found))
        {
            return Verdict::Refused(said);
        }
        match found {
            Found::Nothing | Found::Member(Member::Action(_)) | Found::Item(Item::Broken) => Verdict::Takes,
            Found::Member(Member::Prop(prop)) => self.prop_verdict(cx, name, prop),
            Found::Item(Item::Extern(declared)) if self.is_source(declared) => Verdict::Refused(source_sent_said(at, name)),
            Found::Item(Item::Extern(_)) if !root => Verdict::Refused(outside_root_said(named, name)),
            // An answer lands in a mutation: a line of its own sends only
            // what has no answer.
            Found::Item(Item::Extern(_)) => Verdict::Refused(Said {
                at,
                kind: ids::SEND_NO_MUTATION,
                message: format!("`{name}` has an answer type, so its answer lands in a mutation: `{} name = {name}(…)`", words::SEND),
                fix: ids::SEND_NO_MUTATION.remedy(),
            }),
            Found::Item(Item::Send(send)) if in_steps && self.sends.get(send).is_some_and(|info| info.place == Side::Client) => {
                Verdict::Refused(steps_reach_said(named, &format!("`{name}`, a `{}` with `{} {}`,", words::SEND, words::NEEDS, words::CLIENT)))
            }
            Found::Item(Item::Send(_)) if !root && !in_steps => Verdict::Refused(outside_root_said(named, name)),
            Found::Item(Item::Send(_)) => Verdict::Takes,
            Found::Local(_) if in_steps => Verdict::Refused(steps_value_alone_said(named, &format!("`{name}` is a value of the steps"))),
            found if in_steps => Verdict::Refused(steps_value_alone_said(named, &format!("`{name}` is {}", self.denotes(found)))),
            found => {
                // Only a state of this component is set on a line.
                let mut ways = vec!["run an action of this component on this line".to_string()];
                if matches!(found, Found::Member(Member::State(_))) {
                    ways.push(format!("change `{name}` with `{name} = …`"));
                }
                Verdict::Role(Role { kind: ids::NAME_WRONG_ROLE, does: ", and a line runs an action".to_string(), fix: Remedy::one_of(Written::LineNotAction, "", &ways, ".") })
            }
        }
    }

    /// What an action prop run here takes: the values of its `action(…)`,
    /// or of its `action(…)?`, which its place has run only where a
    /// condition in reach says it is not `none` ([`Self::prop_verdict`]); a
    /// prop that is not an action is not run (`type.mismatch`). `None` when
    /// it was refused, or its type was.
    pub(super) fn prop_takes(&mut self, cx: &Cx<'a>, name: &str, name_span: Span, prop: usize) -> Option<Vec<Ty>> {
        let ty = cx
            .component()
            .and_then(|component| self.components.get(component))
            .and_then(|info| info.props.get(prop))
            .map_or_else(poison, |field| field.ty.clone());
        match ty {
            Ty::Action(takes) => Some(takes),
            Ty::Optional(inner) if matches!(*inner, Ty::Action(_)) => match *inner {
                Ty::Action(takes) => Some(takes),
                _ => Some(Vec::new()),
            },
            ty if is_poison(&ty) => None,
            _ => {
                let found = Found::Member(Member::Prop(prop));
                let verdict = self.prop_role(cx, name, prop).map_or(Verdict::Takes, Verdict::Role);
                self.refuse_verdict(cx, name_span, name, found, verdict);
                None
            }
        }
    }

    /// What a place that runs a prop of `cx`'s component says of `name`,
    /// the prop `prop`, when it holds no action ([`Role`]): it is not run.
    /// None for a prop that holds an action, or one whose type was
    /// refused.
    pub(super) fn prop_role(&self, cx: &Cx<'a>, name: &str, prop: usize) -> Option<Role> {
        let info = cx.component().and_then(|component| self.components.get(component))?;
        let ty = info.props.get(prop).map(|field| &field.ty)?;
        let runs = holds_action(ty) || is_poison(ty);
        (!runs).then(|| Role {
            kind: ids::NAME_WRONG_ROLE,
            does: " that is not an action, so it is not run".to_string(),
            fix: Remedy::written(Written::PropNotAction, format!("Run an action here; `{name}` is a value, read where a value is written.")),
        })
    }

    /// What a place that runs `name`, the prop `prop` of `cx`'s component,
    /// gives it ([`Verdict`]): a prop that holds no action is not run
    /// ([`Self::prop_role`]); an action prop is always given one.
    pub(super) fn prop_verdict(&self, cx: &Cx<'a>, name: &str, prop: usize) -> Verdict {
        match self.prop_role(cx, name, prop) {
            Some(role) => Verdict::Role(role),
            None => Verdict::Takes,
        }
    }

    pub(super) fn outside_root(&mut self, cx: &Cx<'a>, at: Span, name: &str) {
        let said = outside_root_said(at, name);
        self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
    }

    /// The values an action or an action prop takes, in order: `count` of
    /// them, the `index`th of type `take(index)`. Only the values written
    /// are looked at.
    pub(super) fn in_order(
        &mut self,
        cx: &mut Cx<'a>,
        span: Span,
        name: &str,
        arguments: &'a [syn::Argument],
        count: usize,
        take: impl Fn(&Self, usize) -> (Ty, Expected<'a>),
    ) -> Vec<out::Expr> {
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return Vec::new();
        }
        if arguments.len() != count {
            let message = format!("`{name}` takes {count} values, and this gives {}", arguments.len());
            let fix = Remedy::written(Written::InOrderCount, format!("Hand `{name}` {count} values, in the order it receives them."));
            self.refuse(cx.file(), span, ids::CALL_ARGUMENTS, message, fix);
        }
        let mut out = Vec::new();
        for (index, argument) in self.meter.each(arguments.iter().enumerate().take(count)) {
            if let Some(given) = &argument.name {
                self.in_order_named(cx.file(), name, given, argument.value_at);
            }
            let (ty, expected) = take(self, index);
            out.push(self.value(cx, &argument.value, &ty, expected));
        }
        out
    }

    /// Refuses a value handed by name to what takes its values in order,
    /// with the edit that leaves the name out: through the `=`, up to where
    /// the value's text starts ([`syn::Argument::value_at`]), so the whole
    /// value stays, its brackets among it.
    pub(super) fn in_order_named(&mut self, file: usize, name: &str, given: &syn::Name, value_at: Pos) {
        let message = format!("`{name}` takes its values in order, not by name: leave out `{}=`", given.text);
        let fix = Remedy::written(Written::InOrderNamed, format!("Hand `{name}` its values in order, without names."));
        let write = Some(Edit { at: Span::new(given.span.start, value_at), text: String::new() });
        self.raise(Raised { write, ..Raised::new(file, given.span, ids::CALL_ARGUMENTS, message, fix) });
    }

    /// An action's declaration, as another place.
    fn action_declared(&self, component: Option<usize>, action: usize) -> Option<Seen> {
        let info = component.and_then(|component| self.components.get(component))?;
        let name = &info.action_syntax.get(action)?.name;
        Some(Seen { file: info.file, at: name.span, note: format!("`{}` is declared here", name.text) })
    }

    /// An action prop's declaration, as another place.
    fn prop_declared(&self, component: Option<usize>, prop: usize) -> Option<Seen> {
        let info = component.and_then(|component| self.components.get(component))?;
        let name = &info.prop_syntax.get(prop)?.name;
        Some(Seen { file: info.file, at: name.span, note: format!("`{}` is declared here", name.text) })
    }

    /// Why the `index`th value an action of `component` receives is of its
    /// type: the action's own declaration of it.
    pub(super) fn receives_why(&self, component: Option<usize>, action: usize, index: usize) -> Expected<'a> {
        let info = component.and_then(|component| self.components.get(component));
        let syntax: Option<&'a syn::Action> = info.and_then(|info| info.action_syntax.get(action).copied());
        match (info, syntax.and_then(|syntax| Some((syntax, syntax.receives.get(index)?)))) {
            (Some(info), Some((syntax, field))) => Expected::declared(Set::Receives { action: &syntax.name.text }, info.file, &field.name),
            _ => Expected::by(Plain::Refused),
        }
    }

    /// Why each value an action prop of `component` is run with is of its
    /// type: the prop's declaration, `name: action(…)`.
    pub(super) fn action_prop_why(&self, component: Option<usize>, prop: usize) -> Expected<'a> {
        let info = component.and_then(|component| self.components.get(component));
        match info.and_then(|info| Some((info.file, info.prop_syntax.get(prop).copied()?))) {
            Some((file, syntax)) => Expected::declared(Set::ActionProp, file, &syntax.name),
            None => Expected::by(Plain::Refused),
        }
    }

    /// A request written as a line, a prop's action or what a mutation's
    /// `then` runs: `exit`. Only the root makes one. `None` when it was
    /// refused. A line's request runs where it is written, in `cx`; every
    /// other runs later, and `cx` is then its own ([`Checker::later`]).
    ///
    /// `word` is the word written.
    fn request(&mut self, cx: &mut Cx<'a>, expr: &'a syn::Expr, word: ValueWord) -> Option<Request> {
        let (name, arguments) = called(expr)?;
        match word {
            ValueWord::Exit => {
                if arguments.is_empty() {
                    Some(Request::Exit)
                } else {
                    let message = format!("`{name}` takes nothing");
                    let fix = Remedy::written(Written::Alone, format!("Write `{name}` alone."));
                    let write = Some(Edit { at: expr.span, text: name.to_string() });
                    self.raise(Raised { write, ..Raised::new(cx.file(), expr.span, ids::CALL_ARGUMENTS, message, fix) });
                    None
                }
            }
            _ => None,
        }
    }

    /// What a name written where an action of this component or a request
    /// belongs denotes: a request, which is a word, or an action, as
    /// [`Checker::find`] finds it, or, where `props` says one is taken
    /// (`press=`), an action prop. An action or a prop is written with
    /// values only where `with_values` says it may be. Anything else is
    /// refused by what it is. The one rule for each place that names what
    /// runs: a line's request is matched by [`Checker::line`] itself, as
    /// it runs where it is written.
    /// What a place that runs something offers in place of what is not an
    /// action: the ways, written out only for a refusal, which its message
    /// says as a clause and its remedy as a sentence.
    fn offered(&self, offer: Offer) -> (String, Remedy) {
        let request = || format!("a request such as `{}`", words::EXIT);
        let (by, lead, ways, tail) = match offer {
            Offer::Task(root) => {
                let whose = if root { "the root" } else { "this component" };
                (Written::RunnableTask, "", vec![format!("name an action of {whose} that takes nothing")], "")
            }
            Offer::Fill => (Written::RunnableFill, "", vec!["hand the prop an action of the root".to_string(), request()], ""),
            Offer::Press(component)
            | Offer::Change(component, _)
            | Offer::VideoSeconds(component, _)
            | Offer::Scene3dEvent(component, _) => {
                // An action prop only where the component has one.
                let mut ways = vec!["an action of this component".to_string()];
                let props = self.components.get(component).map(|info| info.props.as_slice()).unwrap_or_default();
                if props.iter().any(|prop| matches!(prop.ty, Ty::Action(_))) { // unmetered: a component's own props, walked once at a refusal
                    ways.push("an action prop".to_string());
                }
                (Written::RunnablePress, "name ", ways, ", with the values it takes")
            }
            Offer::Use(component) => {
                // An action prop only where the component has one.
                let mut ways = vec!["an action of this component".to_string()];
                let props = self.components.get(component).map(|info| info.props.as_slice()).unwrap_or_default();
                if props.iter().any(|prop| matches!(prop.ty, Ty::Action(_))) { // unmetered: a component's own props, walked once at a refusal
                    ways.push("an action prop of this component".to_string());
                }
                (Written::RunnableUse, "hand the prop ", ways, ", with the values it takes ahead of the prop's own")
            }
        };
        let clause = format!("{lead}{}{tail}", crate::refusals::joined(&ways));
        (clause, Remedy::one_of(by, lead, &ways, &format!("{tail}.")))
    }

    pub(super) fn runnable(&mut self, cx: &Cx<'a>, value: &syn::Expr, with_values: bool, props: bool, offer: Offer) -> Option<Runnable> {
        let written = called(value);
        if let Some((name, _)) = written {
            if let Some(word) = self.word(cx, name) {
                if word.is_request() {
                    // Where the place takes no request, the one rule its
                    // near names follow too ([`Offer::requests`]).
                    if let Some(said) = request_refused(offer, value.span, name) {
                        self.refuse(cx.file(), said.at, said.kind, said.message, said.fix);
                        return None;
                    }
                    return Some(Runnable::Request(word));
                }
                let (fix, remedy) = self.offered(offer);
                let message = format!("`{name}` is {}, not an action of this component: {fix}", word.what());
                self.refuse(cx.file(), value.span, ids::NAME_WRONG_ROLE, message, remedy);
                return None;
            }
        }
        let Some((name, arguments)) = written else {
            let (fix, remedy) = self.offered(offer);
            let message = format!("this is not an action of this component: {fix}");
            self.refuse(cx.file(), value.span, ids::NAME_WRONG_ROLE, message, remedy);
            return None;
        };
        let found = self.find(cx, name, Space::Value);
        let is_call = matches!(value.kind, syn::ExprKind::Call { .. });
        let runs = Runs { at: value.span, with_values: with_values || !is_call, props, offer };
        if self.refuse_verdict(cx, value.span, name, found, self.runnable_verdict(cx, name, found, runs)) {
            return None;
        }
        match found {
            Found::Member(Member::Action(action)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name_span(value),
                        crate::refs::SymbolId::Action { component: ComponentId(comp_idx), index: action },
                        crate::refs::RefKind::Call,
                        Some(name),
                    );
                }
                return Some(Runnable::Action(action));
            }
            Found::Member(Member::Prop(prop)) => {
                if let Some(comp_idx) = cx.component() {
                    self.record_ref(
                        cx.file(),
                        name_span(value),
                        crate::refs::SymbolId::Prop { component: ComponentId(comp_idx), index: prop },
                        crate::refs::RefKind::Call,
                        Some(name),
                    );
                }
                return Some(Runnable::Prop(prop));
            }
            Found::Nothing if name == words::ONCE => self.once_inside(cx, name_span(value)),
            Found::Nothing => {
                let at = name_span(value);
                let answer = |checker: &mut Self| {
                    if checker.foreign(cx.file(), name, || crate::foreign::name(name, at, first_name(arguments))) {
                        return Unknown::Answered;
                    }
                    Unknown::Near(format!("nothing in reach is named `{name}`"), checker.unknown_remedy(cx, Takes::Runs { props, requests: offer.requests() }, name))
                };
                let verdict = |checker: &Self, near: &'a str, found: Found| checker.runnable_verdict(cx, near, found, runs);
                self.unknown_name(cx, at, name, &[Reads::Name(Takes::Runs { props, requests: offer.requests() })], answer, verdict, |_| None);
            }
            _ => {}
        }
        None
    }

    /// What a place that names what runs, as `runs` says, gives `name`,
    /// where the resolver finds `found` ([`Verdict`]): an action of this
    /// component, and an action prop where `runs.props`, run with the
    /// values it takes where they are written or none are; a prop that
    /// holds no action is not run ([`Self::prop_role`]); an action run with
    /// values where none are taken is no action of this component; a name
    /// of another kind is refused for what it is, with the ways the place
    /// offers ([`Self::offered`]). A task's schedule runs an action with
    /// nothing handed to it, so one that receives values is
    /// `call.arguments` there ([`Self::takes_nothing`]); an action prop is
    /// as [`Self::prop_verdict`] says.
    fn runnable_verdict(&self, cx: &Cx<'a>, name: &str, found: Found, runs: Runs) -> Verdict {
        match found {
            Found::Nothing | Found::Item(Item::Broken) => Verdict::Takes,
            Found::Member(Member::Action(action)) if runs.with_values => match runs.offer {
                Offer::Task(_) if self.receive_count(cx.component(), action) > 0 => Verdict::Raised(self.takes_nothing(cx, name, runs.at, action)),
                Offer::Change(_, kind) => {
                    let count = self.receive_count(cx.component(), action);
                    let last = count.checked_sub(1).map(|last| self.receive(cx.component(), action, last));
                    self.change_verdict(runs.at, name, last.as_ref(), kind)
                }
                Offer::VideoSeconds(_, event) => {
                    let count = self.receive_count(cx.component(), action);
                    let last = count.checked_sub(1).map(|last| self.receive(cx.component(), action, last));
                    self.video_seconds_verdict(runs.at, event, name, last.as_ref())
                }
                Offer::Scene3dEvent(_, kind) => {
                    let count = self.receive_count(cx.component(), action);
                    let last = count.checked_sub(1).map(|last| self.receive(cx.component(), action, last));
                    self.scene3d_event_verdict(runs.at, name, last.as_ref(), kind)
                }
                _ => Verdict::Takes,
            },
            Found::Member(Member::Prop(prop)) if runs.props && runs.with_values => match (self.prop_verdict(cx, name, prop), runs.offer) {
                (Verdict::Takes, Offer::Change(_, kind)) => {
                    let ty = cx.component().and_then(|component| self.components.get(component)).and_then(|info| info.props.get(prop)).map(|field| bare(&field.ty));
                    match ty {
                        Some(Ty::Action(takes)) => self.change_verdict(runs.at, name, takes.last(), kind),
                        _ => Verdict::Takes,
                    }
                }
                (Verdict::Takes, Offer::VideoSeconds(_, event)) => {
                    let ty = cx.component().and_then(|component| self.components.get(component)).and_then(|info| info.props.get(prop)).map(|field| bare(&field.ty));
                    match ty {
                        Some(Ty::Action(takes)) => self.video_seconds_verdict(runs.at, event, name, takes.last()),
                        _ => Verdict::Takes,
                    }
                }
                (Verdict::Takes, Offer::Scene3dEvent(_, kind)) => {
                    let ty = cx.component().and_then(|component| self.components.get(component)).and_then(|info| info.props.get(prop)).map(|field| bare(&field.ty));
                    match ty {
                        Some(Ty::Action(takes)) => self.scene3d_event_verdict(runs.at, name, takes.last(), kind),
                        _ => Verdict::Takes,
                    }
                }
                (verdict, _) => verdict,
            },
            Found::Member(Member::Action(_)) => {
                let (fix, remedy) = self.offered(runs.offer);
                Verdict::Refused(Said { at: runs.at, kind: ids::NAME_WRONG_ROLE, message: format!("this is not an action of this component: {fix}"), fix: remedy })
            }
            _ => {
                let (ways, fix) = self.offered(runs.offer);
                Verdict::Role(Role { kind: ids::NAME_WRONG_ROLE, does: format!(", not an action of this component: {ways}"), fix })
            }
        }
    }

    /// Up to [`LISTED`] of `count` types, for a message, and `…` for the
    /// rest.
    fn listed(&self, count: usize, ty_at: impl Fn(usize) -> Ty) -> String {
        let mut shown: Vec<String> = self.meter.each(0..count.min(LISTED)).map(|index| self.show(&ty_at(index))).collect();
        if count > LISTED {
            shown.push("…".to_string());
        }
        shown.join(", ") // unmetered: at most LISTED and one more
    }

    /// The refusal of `name`, an action that receives values, run at `at`
    /// with nothing handed to it (`call.arguments`), with where it receives
    /// the first.
    fn takes_nothing(&self, cx: &Cx<'a>, name: &str, at: Span, action: usize) -> Raised {
        let message = format!("`{name}` takes values, and nothing hands it any here");
        let fix = Remedy::written(Written::DoTakesValues, format!("Run an action that receives nothing here, one that runs `{name}` with the values it needs."));
        let mut found = Raised::new(cx.file(), at, ids::CALL_ARGUMENTS, message, fix);
        if let Some((file, field)) = self.receives_why(cx.component(), action, 0).declaration() {
            found.also.push(Seen { file, at: field.span, note: format!("`{name}` receives `{}` here", field.text) });
        }
        found
    }

    /// The props of `component` filled by name from `written`, as a row of
    /// the stack or a use in a view writes them, in `cx`, the context of the
    /// component they are written in: one fill for each prop, in the
    /// props' order. A value with no name, a prop named twice, one the
    /// component does not declare and one left out are each refused, with
    /// what to write; a fill is checked by [`Self::fill`]. `None` when the
    /// component is not known.
    pub(super) fn fill_props(
        &mut self,
        cx: &mut Cx<'a>,
        component: usize,
        written: impl IntoIterator<Item = (Option<&'a syn::Name>, &'a syn::Expr, Span)>,
        filler: Filler,
    ) -> Option<Vec<Fill>> {
        let indexed = self.fill_props_indexed(cx, component, written, filler)?;
        Some(self.meter.each(indexed).map(|(_, fill)| fill).collect())
    }

    pub(super) fn fill_props_indexed(
        &mut self,
        cx: &mut Cx<'a>,
        component: usize,
        written: impl IntoIterator<Item = (Option<&'a syn::Name>, &'a syn::Expr, Span)>,
        filler: Filler,
    ) -> Option<Vec<(usize, Fill)>> {
        let file = cx.file();
        let target = self.components.get(component)?;
        // The props of what the row presents or the view uses, and a slot
        // for each: the product of the rows and uses and those props, paid
        // for.
        self.meter.charge(target.props.len().saturating_mul(3));
        let props = target.props.clone();
        let target_file = target.file;
        let component_name = target.syntax.name.text.clone();
        // A component the reader refused a line of may have had the
        // prop a row gives.
        let target_incomplete = self.incomplete_component(component);
        let mut fills: Vec<Option<Fill>> = vec![None; props.len()]; // unmetered: charged above
        let mut given = vec![false; props.len()]; // unmetered: charged above
        // The props a name not among them was meant to be: one for each
        // suggestion, so at most `MAX_LOOKUPS`.
        let mut meant_props: Vec<usize> = Vec::new();
        let mut strays: Vec<Stray<'a>> = Vec::new();
        for (name, value, span) in self.meter.each(written) {
            let (name_text, name_span) = match name {
                Some(name) => (name.text.as_str(), name.span),
                None => match &value.kind {
                    syn::ExprKind::Name(bare) => (bare.as_str(), value.span),
                    _ => {
                        let message = "name the prop this gives: `close=finish`".to_string();
                        let fix = Remedy::written(Written::RowUnnamedValue, format!("Name the prop each value gives, `prop=value`, with the props `{component_name}` declares."));
                        self.refuse(file, span, ids::CALL_ARGUMENTS, message, fix);
                        continue;
                    }
                },
            };
            let prop = match self.components.get(component).and_then(|info| info.members.get(name_text)) {
                Some(Member::Prop(prop)) => *prop,
                Some(Member::State(_)) if matches!(filler, Filler::Preview { .. }) => {
                    let message = format!(
                        "`{component_name}` has no prop `{0}`: `{0}` is a `{1}` of `{component_name}`, and a `{2}` sets props only",
                        name_text,
                        words::STATE,
                        words::PREVIEW
                    );
                    let fix = Remedy::written_ways(
                        Written::PreviewState,
                        format!("Remove `{0}` from this `{1}`, or make `{0}` a prop of `{component_name}`.", name_text, words::PREVIEW),
                        2,
                    );
                    self.refuse(file, name_span, ids::PROPS_UNKNOWN, message, fix);
                    continue;
                }
                _ if target_incomplete => continue,
                _ => {
                    let said = format!("`{component_name}` has no prop `{name_text}`");
                    let pick = self.pick(name_text, |visit| self.props_of(component, visit));
                    // The prop it was meant to be is not refused as
                    // left out too: the one mistake is the one refusal.
                    if let Pick::One(_, What::Member(_, Member::Prop(meant))) = pick {
                        meant_props.push(meant);
                    }
                    let listing = self.props_listed(component);
                    let fix = ids::PROPS_UNKNOWN.remedy();
                    strays.push(Stray { at: name_span, word: name_text, kind: ids::PROPS_UNKNOWN, said, pick, fix, listing });
                    continue;
                }
            };
            match given.get_mut(prop) {
                Some(flag) if !*flag => *flag = true,
                _ => {
                    let message = format!("`{name_text}` is given twice");
                    self.refuse(file, name_span, ids::PROPS_TWICE, message, ids::PROPS_TWICE.remedy());
                    continue;
                }
            }
            let prop_sym = crate::refs::SymbolId::Prop { component: ComponentId(component), index: prop };
            if name.is_some() {
                self.record_ref(file, name_span, prop_sym, crate::refs::RefKind::PropArg, None);
            } else {
                self.record_shorthand_prop(file, name_span, prop_sym, name_text);
            }
            let ty = props.get(prop).map_or_else(poison, |field| field.ty.clone());
            if matches!(filler, Filler::Preview { .. }) && matches!(bare(&ty), Ty::Action(_)) {
                let message = format!(
                    "`{name_text}` is an `{}` prop: actions do nothing in a `{}` and are left out",
                    words::ACTION,
                    words::PREVIEW
                );
                self.refuse(file, span, ids::PREVIEW_ACTION, message, ids::PREVIEW_ACTION.remedy());
                continue;
            }
            let declared = self.components.get(component).and_then(|info| Some((info.syntax, info.prop_syntax.get(prop).copied()?)));
            let expected = match declared {
                Some((syntax, field)) => Expected::declared(Set::Prop { component: &syntax.name.text }, target_file, &field.name),
                None => Expected::by(Plain::Refused),
            };
            let before = self.refusals.len();
            let fill = self.fill(cx, &ty, value, expected, filler);
            if matches!(filler, Filler::Preview { .. })
                && self.refusals.len() == before
                && let Some(Fill::Value(ref checked_expr)) = fill
                && let Some((bad_span, what)) = self.preview_value_error(checked_expr)
            {
                let message = format!(
                    "`{name_text}` in a `{}` cannot use {what}: write the value out as a literal, a shape, a list of these, or a top-level `{}`",
                    words::PREVIEW,
                    words::DERIVE
                );
                self.refuse(file, bad_span, ids::PREVIEW_VALUE, message, ids::PREVIEW_VALUE.remedy());
                continue;
            }
            if let Some(slot) = fills.get_mut(prop) {
                *slot = fill;
            }
        }
        // What the row or the use leaves out, which a prop it gives that
        // the component does not declare may say.
        let use_span = match filler {
            Filler::Row { name } | Filler::Use { name, .. } | Filler::Preview { name } => name,
        };
        let mut needs = Needs::nothing();
        for (index, was_given) in self.meter.each(given.iter().enumerate()) {
            // A prop declared where the reader refused text, or left a
            // block incomplete, may not be the target's.
            let unsure = props.get(index).is_some_and(|field| self.incomplete(target_file, field.name.span));
            let optional_action = matches!(filler, Filler::Preview { .. })
                && props.get(index).is_some_and(|field| matches!(bare(&field.ty), Ty::Action(_)));
            if !was_given && !unsure && !optional_action && !meant_props.contains(&index) { // unmetered: at most MAX_LOOKUPS
                let default_expr = self
                    .components
                    .get(component)
                    .and_then(|info| info.prop_defaults.get(index))
                    .and_then(Option::as_ref)
                    .cloned();
                if let Some(default_expr) = default_expr {
                    let instantiated = self.instantiate_default_expr(file, &default_expr, use_span);
                    if let Some(slot) = fills.get_mut(index) {
                        *slot = Some(Fill::Value(instantiated));
                    }
                } else if let Some(field) = props.get(index) {
                    if matches!(field.ty, Ty::Optional(_)) && !matches!(bare(&field.ty), Ty::Action(_)) {
                        if let Some(slot) = fills.get_mut(index) {
                            *slot = Some(Fill::Value(out::Expr {
                                span: use_span,
                                ty: field.ty.clone(),
                                kind: out::ExprKind::None,
                            }));
                        }
                    } else {
                        needs.names.push(field.name.text.clone());
                    }
                }
            }
        }
        // Said only for a row or a use with a mistake in what it gives.
        if !strays.is_empty() || !needs.names.is_empty() {
            needs.owner = format!("`{component_name}`");
            needs.declared = self.props_listed(component).and_then(|listing| listing.declared);
        }
        if let Some(first) = needs.names.first() {
            let names = listed(needs.names.iter().map(String::as_str), needs.names.len()); // unmetered: at most MAX_LISTED taken
            let one = needs.names.len() == 1;
            let (at, kind, message, fix) = match filler {
                Filler::Row { name } => {
                    let (message, fix) = if one {
                        (
                            format!("`{component_name}` needs {names}, and this row does not give it"),
                            Remedy::written(Written::RowNeedsOne, format!("Give `{first}` on this row: `{first}=…`, in the brackets after `{component_name}`.")),
                        )
                    } else {
                        (
                            format!("`{component_name}` needs {names}, and this row does not give them"),
                            Remedy::written(Written::RowNeedsMany, format!("Give each on this row: `{}`, in the brackets after `{component_name}`.", given_each(&needs.names))),
                        )
                    };
                    (name, ids::ROUTE_PROP_NOT_GIVEN, message, fix)
                }
                Filler::Use { name, .. } => {
                    let (message, fix) = if one {
                        (
                            format!("`{component_name}` needs {names}, and this use does not give it"),
                            Remedy::written(Written::UseNeedsOne, format!("Give `{first}` where `{component_name}` is used: `{first}=…`, in the brackets after `{component_name}`.")),
                        )
                    } else {
                        (
                            format!("`{component_name}` needs {names}, and this use does not give them"),
                            Remedy::written(
                                Written::UseNeedsMany,
                                format!("Give each where `{component_name}` is used: `{}`, in the brackets after `{component_name}`.", given_each(&needs.names)),
                            ),
                        )
                    };
                    (name, ids::PROPS_MISSING, message, fix)
                }
                Filler::Preview { name } => {
                    let (message, fix) = if one {
                        (
                            format!("`{component_name}` needs {names}, and this `{}` does not give it", words::PREVIEW),
                            Remedy::written(
                                Written::PreviewNeedsOne,
                                format!("Give `{first}` in this `{}`: `{first}=…`, in the brackets after `{component_name}`.", words::PREVIEW),
                            ),
                        )
                    } else {
                        (
                            format!("`{component_name}` needs {names}, and this `{}` does not give them", words::PREVIEW),
                            Remedy::written(
                                Written::PreviewNeedsMany,
                                format!("Give each in this `{}`: `{}`, in the brackets after `{component_name}`.", words::PREVIEW, given_each(&needs.names)),
                            ),
                        )
                    };
                    (name, ids::PROPS_MISSING, message, fix)
                }
            };
            needs.missing = Some(Missing { at, kind, message, fix, also: Vec::new() });
        }
        self.given_by_name(file, strays, needs);
        Some(self.meter.each(fills.into_iter().enumerate()).filter_map(|(prop, fill)| Some((prop, fill?))).collect())
    }

    /// Where a prop value in a `preview` first uses something that is not
    /// written out (a resource, `here`, `since`, a top-level `derive` that
    /// reads from a resource or the clock, or a worked-out expression).
    /// Walked iteratively with a work list so deep trees and long top-level
    /// `derive` chains never deepen the call stack.
    fn preview_value_error(&self, expr: &out::Expr) -> Option<(Span, &'static str)> {
        enum Item<'e> {
            Expr(&'e out::Expr),
            Field(Span),
        }
        let mut work = vec![Item::Expr(expr)];
        while let Some(next) = work.pop() {
            if !self.meter.charge(1) {
                return None;
            }
            let expr = match next {
                Item::Expr(expr) => expr,
                Item::Field(span) => return Some((span, "a field read")),
            };
            match &expr.kind {
                out::ExprKind::Number(_)
                | out::ExprKind::Boolean(_)
                | out::ExprKind::Text(_)
                | out::ExprKind::None
                | out::ExprKind::Duration(_)
                | out::ExprKind::Refused => {}
                out::ExprKind::Negative(inner) if matches!(inner.kind, out::ExprKind::Number(_) | out::ExprKind::Duration(_)) => {}
                out::ExprKind::As(inner) => work.push(Item::Expr(inner)),
                out::ExprKind::Read(read) => match read {
                    out::Read::Value { .. } => {}
                    out::Read::Fact(fact) => {
                        if !self.fact_is_static(fact.0) {
                            return Some((expr.span, "a top-level `derive` that reads from a resource or the clock"));
                        }
                    }
                    out::Read::Resource(_) | out::Read::Asked(_) => return Some((expr.span, "a resource")),
                    out::Read::AppOpen => return Some((expr.span, "`app.open`")),
                    _ => return Some((expr.span, "a value that is not written out")),
                },
                out::ExprKind::Template(parts) => {
                    for part in self.meter.each(parts.iter()) {
                        if let out::Part::Value(value) = part {
                            return Some((value.span, "a template"));
                        }
                    }
                }
                out::ExprKind::List(items) => {
                    for item in self.meter.each(items.iter().rev()) {
                        work.push(Item::Expr(item));
                    }
                }
                out::ExprKind::Call(out::Call::Shape { spread, fields, .. }) => {
                    for field in self.meter.each(fields.iter().rev()) {
                        if let out::ShapeField::Explicit(expr) = field {
                            work.push(Item::Expr(expr));
                        }
                    }
                    if let Some(base) = spread.as_deref() {
                        work.push(Item::Expr(base));
                    }
                }
                out::ExprKind::Field { of, .. } => {
                    work.push(Item::Field(expr.span));
                    work.push(Item::Expr(of));
                }
                out::ExprKind::Call(out::Call::Since(_)) => return Some((expr.span, "`since`")),
                _ => return Some((expr.span, "a value that is worked out")),
            }
        }
        None
    }

    /// Whether top-level `derive` `fact` evaluates from constants alone (reads
    /// no resource, `here`, clock, or runtime host state). Walked iteratively
    /// with an explicit work list and visited set so arbitrary chains of
    /// top-level `derive`s run in linear time and constant stack space.
    fn fact_is_static(&self, fact: usize) -> bool {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut work: Vec<&out::Expr> = Vec::new();
        if seen.insert(fact)
            && let Some(value) = self.facts.get(fact).and_then(|info| info.value.as_ref())
        {
            work.push(value);
        }
        while let Some(expr) = work.pop() {
            if !self.meter.charge(1) {
                return true;
            }
            match &expr.kind {
                out::ExprKind::Read(read) => match read {
                    out::Read::Value { .. } | out::Read::Parameter(_) | out::Read::Let(_) | out::Read::Matched(_) => {}
                    out::Read::Fact(next) => {
                        if seen.insert(next.0)
                            && let Some(value) = self.facts.get(next.0).and_then(|info| info.value.as_ref())
                        {
                            work.push(value);
                        }
                    }
                    out::Read::Resource(_)
                    | out::Read::AppOpen
                    | out::Read::Asked(_)
                    | out::Read::Mutation(_)
                    | out::Read::State(_)
                    | out::Read::Derive(_)
                    | out::Read::Prop(_) => return false,
                },
                out::ExprKind::Call(call) => match call {
                    out::Call::Since(_)
                    | out::Call::Pending(_)
                    | out::Call::Failed(_)
                    | out::Call::Failure(_)
                    | out::Call::ReadPending(_)
                    | out::Call::ReadFailed(_)
                    | out::Call::ReadFailure(_)
                    | out::Call::Current(_)
                    | out::Call::Env(_)
                    | out::Call::HasSlot(_)
                    | out::Call::Router(_) => return false,
                    out::Call::Shape { spread, fields, .. } => {
                        if let Some(base) = spread.as_deref() {
                            work.push(base);
                        }
                        for field in self.meter.each(fields.iter()) {
                            if let out::ShapeField::Explicit(expr) = field {
                                work.push(expr);
                            }
                        }
                    }
                    out::Call::TaggedVariant { arguments, .. } => {
                        for arg in self.meter.each(arguments.iter()) {
                            work.push(arg);
                        }
                    }
                    out::Call::Function { arguments, .. } => {
                        for arg in self.meter.each(arguments.iter()) {
                            work.push(&arg.value);
                        }
                    }
                    out::Call::Valid { of, .. }
                    | out::Call::Problem { of, .. }
                    | out::Call::BuiltinLength(of)
                    | out::Call::BuiltinAbs(of)
                    | out::Call::BuiltinParseInt(of)
                    | out::Call::BuiltinParseNumber(of)
                    | out::Call::BuiltinRound { value: of, .. }
                    | out::Call::BuiltinSum { list: of, .. }
                    | out::Call::BuiltinSortBy { list: of, .. } => work.push(of),
                    out::Call::BuiltinParseDigits { text, width } => {
                        work.push(text);
                        work.push(width);
                    }
                    out::Call::BuiltinMap { list, body, .. }
                    | out::Call::BuiltinFilter { list, body, .. }
                    | out::Call::BuiltinFind { list, body, .. }
                    | out::Call::BuiltinAny { list, body, .. }
                    | out::Call::BuiltinAll { list, body, .. }
                    | out::Call::BuiltinCount { list, body, .. } => {
                        work.push(list);
                        work.push(body);
                    }
                    out::Call::BuiltinContains { list, value }
                    | out::Call::BuiltinRemove { list, value }
                    | out::Call::BuiltinAppend { list, value }
                    | out::Call::BuiltinToggle { list, value } => {
                        work.push(list);
                        work.push(value);
                    }
                },
                _ => {
                    expr.each_part(&mut |part| work.push(part));
                }
            }
        }
        true
    }

    /// What a route's row or a use gives one prop, in `cx`, the context of
    /// the component it is written in. An action prop is handed an action
    /// of that component, with the values it takes ahead of the prop's own:
    /// on a row, a root action or a request written in place; on a use, an
    /// action of the component whose view holds it, or one of its action
    /// props ([`Checker::runnable`]).
    fn fill(&mut self, cx: &mut Cx<'a>, ty: &Ty, value: &'a syn::Expr, expected: Expected<'a>, filler: Filler) -> Option<Fill> {
        // A prop whose type was refused is given nothing more to refuse.
        if is_poison(ty) {
            return None;
        }
        let Ty::Action(takes) = bare(ty).clone() else {
            return Some(Fill::Value(self.value(cx, value, ty, expected)));
        };
        let span = value.span;
        let (name, arguments) = called(value).unwrap_or(("", &[]));
        if self.refuse_spread_arguments(cx.file(), arguments, &format!("`{name}`")) {
            return None;
        }
        let (props, offer, whose) = match filler {
            Filler::Row { .. } => (false, Offer::Fill, "the root"),
            Filler::Use { parent, .. } => (true, Offer::Use(parent), "this component"),
            Filler::Preview { .. } => return None,
        };
        let component = cx.component();
        let handed = match self.runnable(cx, value, true, props, offer)? {
            Runnable::Action(action) => Handed::Action(action),
            Runnable::Prop(prop) => Handed::Prop(prop, self.prop_takes(cx, name, name_span(value), prop)?),
            Runnable::Request(word) => {
                // It runs when the presented screen runs the prop: later,
                // in a context of its own.
                let mut own = self.later(cx.site());
                let request = self.request(&mut own, value, word);
                cx.server |= own.server;
                return request.map(|request| Fill::Request { span, request });
            }
        };
        // The type of the `index`th value what is handed receives, and why.
        let receive = |checker: &Self, index: usize| match &handed {
            Handed::Action(action) => checker.receive(component, *action, index),
            Handed::Prop(_, receives) => receives.get(index).cloned().unwrap_or_else(poison),
        };
        let count = match &handed {
            Handed::Action(action) => self.receive_count(component, *action),
            Handed::Prop(_, receives) => receives.len(),
        };
        // The values it receives are read one at a time: those written
        // here, and the rest, which the prop hands it, at most one.
        let mut leading = Vec::new();
        for (index, argument) in self.meter.each(arguments.iter().enumerate().take(count)) {
            if let Some(given) = &argument.name {
                self.in_order_named(cx.file(), name, given, argument.value_at);
            }
            let why = match &handed {
                Handed::Action(action) => self.receives_why(component, *action, index),
                Handed::Prop(prop, _) => self.action_prop_why(component, *prop),
            };
            let receives = receive(self, index);
            leading.push(self.value(cx, &argument.value, &receives, why));
        }
        let given = arguments.len();
        let fit = given <= count
            && count.saturating_sub(given) == takes.len()
            && self.meter.each(takes.iter().enumerate()).all(|(index, take)| fits(&receive(self, given.saturating_add(index)), take) == Fit::Yes);
        if !fit {
            let hands = self.listed(takes.len(), |index| takes.get(index).cloned().unwrap_or_else(poison));
            let message =
                format!("`{name}` takes ({}), and with the {given} values given here, the prop hands it ({hands})", self.listed(count, |index| receive(self, index)),);
            // What to write here: the action's declaration is read at its
            // other places too, so it is only the `also`. The values it
            // receives before the prop's are handed here only when its
            // last values take what the prop hands.
            let lead = count.checked_sub(takes.len());
            let leads = lead.is_some_and(|lead| {
                self.meter.each(takes.iter().enumerate()).all(|(index, take)| fits(&receive(self, lead.saturating_add(index)), take) == Fit::Yes)
            });
            let fix = match lead {
                Some(lead) if leads => Remedy::one_of(
                    Written::FillLeading,
                    "",
                    &[
                        format!("hand `{name}` its first {lead} values here, `{name}(…)`, before the ones the prop hands it"),
                        format!("hand the prop an action of {whose} that receives ({hands}) and runs `{name}` with the values it needs"),
                    ],
                    ".",
                ),
                _ => Remedy::written(
                    Written::FillReceives,
                    format!("Hand the prop an action of {whose} that receives ({hands}) and runs `{name}` with the values it needs."),
                ),
            };
            let mut found = Raised::new(cx.file(), span, ids::TYPE_MISMATCH, message, fix);
            let declared = match &handed {
                Handed::Action(action) => self.action_declared(component, *action),
                Handed::Prop(prop, _) => self.prop_declared(component, *prop),
            };
            found.also.extend(declared); // unmetered: at most one
            self.raise(found);
        }
        Some(match handed {
            Handed::Action(action) => Fill::Action { span, action, leading },
            Handed::Prop(prop, _) => Fill::Prop { span, prop, leading },
        })
    }

    /// Each `on` line of `component` (the root, or a recording component),
    /// in the order written. The name after `on` is an event declared in
    /// reach (`on.not_event`), heard once (`on.twice`); the line beneath
    /// names an action of that component that takes the first of the event's
    /// values, as many as it has parameters, each of the same type
    /// (`on.action`). On the root, the server starts what an `event server`
    /// starts, so the program needs the server. On a recording, `navigate`
    /// and `once` are refused and nothing is kept for emission.
    fn hearings(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let is_root = info.root;
        let file = info.file;
        let comp_name = info.syntax.name.text.clone();
        let syntaxes = info.hearing_syntax.clone();
        let mut hearings = Vec::new();
        // Each event heard so far, and where its `on` line names it.
        let mut heard: Vec<(usize, Span)> = Vec::new();
        // First `event web` heard by `on` in the root component.
        let mut first_web: Option<(Span, String)> = None;
        for hearing in self.meter.each(syntaxes) {
            let name = hearing.event.text.as_str();
            let at = Span::new(hearing.span.start, hearing.event.span.end);
            let found = self.files.get(file).and_then(|info| info.scope.get(name)).copied();
            let event = match found {
                Some(Item::Event(event)) => {
                    self.record_ref(
                        file,
                        hearing.event.span,
                        crate::refs::SymbolId::Event(event),
                        crate::refs::RefKind::EventRef,
                        Some(name),
                    );
                    event
                }
                Some(Item::Broken) => continue,
                // A line the reader refused at the top of the file may
                // have declared it.
                None if self.files.get(file).is_some_and(|info| info.lost) => continue,
                other => {
                    let message = match other {
                        None => format!("nothing in reach declares `{name}`, and `{}` hears an event an `{}` line declares", words::ON, words::EVENT),
                        Some(item) => format!("`{name}` is {}, and `{}` hears an event", self.denotes(Found::Item(item)), words::ON),
                    };
                    self.refuse(file, hearing.event.span, ids::ON_NOT_EVENT, message, ids::ON_NOT_EVENT.remedy());
                    continue;
                }
            };
            if let Some(&(_, first)) = self.meter.each(heard.iter()).find(|(seen, _)| *seen == event) {
                let message = format!("`{name}` is heard on an `{}` line above this one, and an event is heard once", words::ON);
                let mut raised = Raised::new(file, at, ids::ON_TWICE, message, ids::ON_TWICE.remedy());
                raised.also.push(Seen { file, at: first, note: format!("`{} {name}` is here first", words::ON) });
                self.raise(raised);
                continue;
            }
            heard.push((event, hearing.event.span));
            // An opened link's address is the router's to go to, and it
            // starts nothing for `once` to count.
            let navigate = self.is_navigate(event);
            if navigate && !is_root {
                let message = format!(
                    "`{} {name}` hands its action a location for a router, and recording `{comp_name}` has no router",
                    words::ON
                );
                self.refuse(file, at, ids::NAVIGATE_ROUTES, message, ids::NAVIGATE_ROUTES.remedy());
                continue;
            }
            if navigate && self.router_name().is_none() {
                // A refused line may have been the table.
                if !self.table_unsure_in(file) {
                    self.ruled(file, at, ids::NAVIGATE_ROUTES, ids::NAVIGATE_ROUTES.remedy());
                }
                continue;
            }
            let once = match hearing.limit {
                syn::Limit::None => None,
                syn::Limit::Once(word) => Some(word),
                syn::Limit::Per(length) => Some(length.span),
            };
            if !is_root
                && let Some(once) = once
            {
                let message = format!(
                    "recording `{comp_name}` never starts an Experience, and `{}` limits how often one starts",
                    words::ONCE
                );
                self.refuse(file, once, ids::ONCE_INSIDE, message, ids::ONCE_INSIDE.remedy());
                continue;
            }
            if let (true, Some(once)) = (navigate, once) {
                self.ruled(file, once, ids::NAVIGATE_ONCE, ids::NAVIGATE_ONCE.remedy());
                continue;
            }
            // A line beneath it the reader refused is refused already.
            let Some(written) = &hearing.action else { continue };
            let Some(action) = self.heard_action(component, file, name, event, written) else { continue };
            if !is_root {
                continue;
            }
            let Some(info) = self.events.get(event) else { continue };
            let side = info.place;
            if side == Side::Web {
                if let Some((first_at, first_name)) = &first_web {
                    let message = format!(
                        "`{} {name}` is a second `{} {}` entry hearing; an Experience may hear at most one `{} {}`",
                        words::ON,
                        words::EVENT,
                        words::WEB,
                        words::EVENT,
                        words::WEB
                    );
                    let mut raised = Raised::new(file, at, ids::EVENT_WEB_MULTIPLE, message, ids::EVENT_WEB_MULTIPLE.remedy());
                    raised.also.push(Seen {
                        file,
                        at: *first_at,
                        note: format!("`{} {first_name}` is the hosted web entry event here first", words::ON),
                    });
                    self.raise(raised);
                    continue;
                }
                first_web = Some((at, name.to_string()));
            }
            let declared = &info.syntax.name.text;
            let shipped = self.files.get(info.file).is_some_and(|info| info.shipped);
            let host = if shipped { format!("{}{declared}", words::HOST_EVENT_MARK) } else { declared.clone() };
            let values = info.signature.parameters.clone();
            let limit = match hearing.limit {
                syn::Limit::None => Frequency::Always,
                syn::Limit::Once(_) => Frequency::Once,
                syn::Limit::Per(length) => Frequency::Every(length),
            };
            if side == Side::Server {
                self.needs_server = true;
            }
            let declared_needs = if !hearing.needs.is_empty() {
                match crate::capabilities::parse_needs_clause(&hearing.needs) {
                    Ok(Some(needs)) => {
                        if let Some(bad) = needs.first_param_pattern() {
                            let message = format!(
                                "`needs {}` on an `on` line cannot use `<param>` placeholders",
                                bad.pattern
                            );
                            self.refuse(
                                file,
                                bad.span,
                                ids::CAPABILITY_INVALID_ANNOTATION,
                                message,
                                ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                            );
                            None
                        } else {
                            Some(needs)
                        }
                    }
                    Ok(None) => None,
                    Err((span, message)) => {
                        self.refuse(
                            file,
                            span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                        None
                    }
                }
            } else {
                None
            };
            if let Some(needs) = &declared_needs
                && needs.has_core(crate::capabilities::CoreCapability::Server)
            {
                self.needs_server = true;
                if self.standalone {
                    let message = format!(
                        "`{} {name}  needs server` requires a remote server, which is not available in standalone mode",
                        words::ON
                    );
                    self.refuse(
                        file,
                        needs.span,
                        ids::STANDALONE_SERVER_DECLARATION,
                        message,
                        ids::STANDALONE_SERVER_DECLARATION.remedy(),
                    );
                }
            }
            let within = if let Some(dur) = hearing.within {
                if navigate || side != Side::Server {
                    let message = format!(
                        "`{}` on an `{}` line is only for `{} {}` events that may arrive while the person is away",
                        words::WITHIN,
                        words::ON,
                        words::EVENT,
                        words::SERVER
                    );
                    self.refuse(file, dur.span, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
                    None
                } else if !duration_millis(&dur).is_some_and(|ms| (1..=primer_plan::limits::MAX_GOAL_WITHIN_MS).contains(&ms)) {
                    let message = format!(
                        "`{} {}` must be between `1ms` and `90d`",
                        words::WITHIN,
                        dur.written()
                    );
                    self.refuse(file, dur.span, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
                    None
                } else {
                    Some(dur)
                }
            } else {
                None
            };
            let otherwise = if let Some(else_name) = &hearing.otherwise {
                if within.is_none() {
                    if hearing.within.is_none() {
                        let message = format!(
                            "`{} {}` requires a finite `{} <duration>` window before it",
                            words::ELSE,
                            else_name.text,
                            words::WITHIN
                        );
                        self.refuse(file, else_name.span, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
                    }
                    None
                } else {
                    let mut cx = self.cx(Site::Component(component));
                    let else_expr = syn::Expr {
                        span: else_name.span,
                        kind: syn::ExprKind::Name(else_name.text.clone()),
                    };
                    self.task_action(&mut cx, &else_expr, true)
                }
            } else {
                None
            };
            if side == Side::Server
                && within.is_none()
                && hearing.within.is_none()
                && let Some(needs) = &declared_needs
                && (needs.has_core(crate::capabilities::CoreCapability::Ui)
                    || needs.has_core(crate::capabilities::CoreCapability::Client))
            {
                let message = format!(
                    "`{} {name}  needs ui` on an `{} {}` requires a finite `{} <duration>` (up to 90d), such as `{} {name}  needs ui  {} 3d`",
                    words::ON,
                    words::EVENT,
                    words::SERVER,
                    words::WITHIN,
                    words::ON,
                    words::WITHIN
                );
                self.refuse(file, needs.span, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
            }
            let mut need_core = declared_needs
                .as_ref()
                .map(crate::capabilities::CoreNeeds::from_declared)
                .unwrap_or_default();
            let mut need_domain = BTreeSet::new();
            if let Some(declared) = &declared_needs {
                for cap in self.meter.each(declared.static_domain_ids()) {
                    need_domain.insert(cap);
                }
            }
            if let Some(work) = self.components.get(component).and_then(|c| c.actions.get(action)) {
                need_core.merge(work.core_needs);
                if work.handing.presents() {
                    need_core.ui = true;
                }
                for cap in self.meter.each(&work.domain_needs) {
                    need_domain.insert(cap.clone());
                }
            }
            let needs = need_core.canonical_names(&need_domain);
            let decl = out::HearingDecl {
                span: hearing.span,
                event: hearing.event.clone(),
                host,
                side,
                values,
                limit,
                action,
                navigate,
                within,
                otherwise,
                needs,
            };
            hearings.push((decl, event, written.span));
        }
        if is_root
            && let Some(info) = self.components.get_mut(component)
        {
            info.hearings = hearings;
        }
    }

    /// Whether `event` is `nux/app`'s `navigate`
    /// ([`crate::library::NAVIGATE`]), the one an opened link's address
    /// raises.
    pub(super) fn is_navigate(&self, event: usize) -> bool {
        let (path, name) = crate::library::NAVIGATE;
        self.events.get(event).is_some_and(|info| info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path))
    }

    /// The action an `on` line runs, by position among `component`'s: an
    /// action of `component` named alone, which takes the first of the
    /// event's values, as many as it has parameters, each of the same type
    /// (`on.action`).
    fn heard_action(&mut self, component: usize, file: usize, event_name: &str, event: usize, written: &'a syn::Expr) -> Option<usize> {
        let info = self.components.get(component)?;
        let is_root = info.root;
        let comp_name = info.syntax.name.text.clone();
        let shape = if is_root {
            format!(
                "beneath `{} {event_name}` is one action of the root, alone or inside `{}(…)`",
                words::ON,
                words::ONCE
            )
        } else {
            format!("beneath `{} {event_name}` is one action of `{comp_name}`", words::ON)
        };
        let syn::ExprKind::Name(name) = &written.kind else {
            let message = match &written.kind {
                syn::ExprKind::Call { name, .. } => format!("{shape}, named without brackets: `{}` takes the event's values itself", name.text),
                _ => format!("{shape}, and this is not the name of one"),
            };
            self.refuse(file, written.span, ids::ON_ACTION, message, ids::ON_ACTION.remedy());
            return None;
        };
        let found = self.components.get(component)?.members.get(name.as_str()).copied();
        let action = match found {
            Some(Member::Action(action)) => action,
            Some(member) => {
                let message = format!("`{name}` is {}: {shape}", self.denotes(Found::Member(member)));
                self.refuse(file, written.span, ids::ON_ACTION, message, ids::ON_ACTION.remedy());
                return None;
            }
            None => {
                let cx = self.cx(Site::Component(component));
                // A line the reader refused, in the component or at the top of
                // its file, may have declared it.
                if matches!(self.find(&cx, name.as_str(), Space::Value), Found::Item(Item::Broken)) {
                    return None;
                }
                // A name spelled near one of the component's actions is given
                // that action back.
                let message = if is_root {
                    format!("`{name}` is nothing the root declares: {shape}")
                } else {
                    format!("`{name}` is nothing `{comp_name}` declares: {shape}")
                };
                let pick = self.pick(name.as_str(), |visit| self.names_in_reach(&cx, Takes::Action, visit));
                self.not_in_set(file, written.span, written.span, ids::ON_ACTION, message, pick, ids::ON_ACTION.remedy(), |_| None);
                return None;
            }
        };
        let info = self.components.get(component)?;
        let receives = info.receives.get(action).cloned().unwrap_or_default();
        let declared = info.action_syntax.get(action).map(|syntax| syntax.name.span);
        let values: Vec<out::FieldDecl> = self.events.get(event).map(|info| info.signature.parameters.clone()).unwrap_or_default();
        // `on navigate`'s action takes the one location, never less.
        let location = |field: &out::FieldDecl| field.ty == Ty::Place || is_poison(&field.ty);
        if self.is_navigate(event) && !matches!(receives.as_slice(), [only] if location(only)) {
            self.ruled(file, written.span, ids::NAVIGATE_ACTION, ids::NAVIGATE_ACTION.remedy());
            return None;
        }
        let wrong = if receives.len() > values.len() {
            let counted = |count: usize| if count == 1 { "1 value".to_owned() } else { format!("{count} values") };
            Some(format!(
                "`{name}` takes {}, and `{event_name}` has {}: the action takes the event's values in order, all of them, the first few, or none",
                counted(receives.len()),
                counted(values.len())
            ))
        } else {
            self.meter.each(receives.iter().zip(values.iter())).find_map(|(takes, value)| {
                if is_poison(&takes.ty) || is_poison(&value.ty) || takes.ty == value.ty {
                    return None;
                }
                Some(format!(
                    "`{name}` takes `{}` as a `{}`, and `{event_name}`'s value in that place, `{}`, is a `{}`",
                    takes.name.text,
                    self.show(&takes.ty),
                    value.name.text,
                    self.show(&value.ty)
                ))
            })
        };
        if let Some(message) = wrong {
            let mut raised = Raised::new(file, written.span, ids::ON_ACTION, message, ids::ON_ACTION.remedy());
            if let Some(at) = declared {
                raised.also.push(Seen { file, at, note: format!("`{name}` is declared here") });
            }
            self.raise(raised);
            return None;
        }
        self.record_ref(
            file,
            written.span,
            crate::refs::SymbolId::Action { component: ComponentId(component), index: action },
            crate::refs::RefKind::Call,
            Some(name.as_str()),
        );
        Some(action)
    }

    /// Each task of `component` (the root, or a recording component), in the
    /// order written: its `when` and key, and the action its schedule names.
    /// On the root, also whether it can come due only while the person is
    /// here ([`Checker::only_while_here`]), whether its `when` or key reads
    /// what only the person's device knows ([`Checker::reads_phone_fact`]),
    /// its waiting condition ([`Checker::waiting_condition`]), and whether it
    /// can start an Experience (`once.inside`). On a recording, `once` is
    /// refused and nothing is kept for emission.
    fn tasks(&mut self, component: usize) {
        let Some(info) = self.components.get(component) else { return };
        let is_root = info.root;
        let file = info.file;
        let comp_name = info.syntax.name.text.clone();
        let syntaxes = info.task_syntax.clone();
        let mut tasks = Vec::new();
        let mut phones = Vec::new();
        let mut walk = Prepared::default();
        let mut outside: Prepared<Outside> = Prepared::default();
        let mut walks = Walks::default();
        for task in self.meter.each(syntaxes) {
            let mut cx = self.cx(Site::Component(component));
            let declared_needs = if !task.needs.is_empty() {
                match crate::capabilities::parse_needs_clause(&task.needs) {
                    Ok(Some(needs)) => {
                        if let Some(bad) = needs.first_param_pattern() {
                            let message = format!(
                                "`needs {}` on a `task` cannot use `<param>` placeholders",
                                bad.pattern
                            );
                            self.refuse(
                                file,
                                bad.span,
                                ids::CAPABILITY_INVALID_ANNOTATION,
                                message,
                                ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                            );
                            None
                        } else {
                            Some(needs)
                        }
                    }
                    Ok(None) => None,
                    Err((span, message)) => {
                        self.refuse(
                            file,
                            span,
                            ids::CAPABILITY_INVALID_ANNOTATION,
                            message,
                            ids::CAPABILITY_INVALID_ANNOTATION.remedy(),
                        );
                        None
                    }
                }
            } else {
                None
            };
            let decl_needs_ui = declared_needs
                .as_ref()
                .is_some_and(|n| n.has_core(crate::capabilities::CoreCapability::Ui));
            let decl_needs_client = declared_needs
                .as_ref()
                .is_some_and(|n| n.has_core(crate::capabilities::CoreCapability::Client));
            let decl_needs_server = declared_needs
                .as_ref()
                .is_some_and(|n| n.has_core(crate::capabilities::CoreCapability::Server));
            let raw_when = match &task.when {
                Some(expr) => self.condition(&mut cx, expr, Condition::When),
                None => out::Expr {
                    span: task.needs.span.unwrap_or(task.name.span),
                    ty: Ty::Boolean,
                    kind: if decl_needs_ui {
                        out::ExprKind::Read(out::Read::AppOpen)
                    } else {
                        out::ExprKind::Boolean(true)
                    },
                },
            };
            // A task with `needs ui` only arms and ticks while `app.open` holds:
            // conjoin `when` with `app.open` unless `when` already requires it.
            let when = if decl_needs_ui && !self.only_while_here(&raw_when) {
                let app_open = out::Expr {
                    span: task.needs.span.unwrap_or(raw_when.span),
                    ty: Ty::Boolean,
                    kind: out::ExprKind::Read(out::Read::AppOpen),
                };
                out::Expr {
                    span: raw_when.span,
                    ty: Ty::Boolean,
                    kind: out::ExprKind::Binary {
                        operator: syn::Operator::And,
                        left: Box::new(raw_when),
                        right: Box::new(app_open),
                    },
                }
            } else {
                raw_when
            };
            if !is_root {
                let _ = task.key.as_ref().map(|key| self.task_key(&mut cx, key));
                // A task whose schedule the reader refused is refused already.
                let Some(written) = &task.schedule else { continue };
                if let Some(at) = written.once {
                    let message = format!(
                        "recording `{comp_name}` never starts an Experience, and `{}` limits how often one starts",
                        words::ONCE
                    );
                    self.refuse(file, at, ids::ONCE_INSIDE, message, ids::ONCE_INSIDE.remedy());
                }
                let _ = self.task_action(&mut cx, &written.action, false);
                continue;
            }
            let only_here = decl_needs_ui || self.only_while_here(&when);
            let (waits, open) = self.waiting_condition(component, &when, &mut walks);
            let key = task.key.as_ref().map(|key| self.task_key(&mut cx, key));
            if cx.server || decl_needs_server {
                self.needs_server = true;
            }
            let phone = match self.reads_phone_fact(component, &when, &mut walk) {
                Some(read) => Some((read, true)),
                None => key.as_ref().and_then(|key| self.reads_phone_fact(component, key, &mut walk)).map(|read| (read, false)),
            };
            // A task whose schedule the reader refused is refused already.
            let Some(written) = &task.schedule else { continue };
            let schedule = match written.runs {
                syn::Runs::After(length) => Schedule::After(length),
                syn::Runs::AfterNext { time, .. } => Schedule::AfterNext(time),
                syn::Runs::Every(length) => Schedule::Every(length),
                syn::Runs::Change => Schedule::Change,
            };
            let task_phone_flag = phone.is_some() || decl_needs_client;
            let within = if let Some(dur) = written.within {
                if matches!(schedule, Schedule::Change) {
                    let message = format!(
                        "`{}` cannot be used on `change(...)`: a `change` task already waits for `ui`/`client` automatically",
                        words::WITHIN
                    );
                    self.refuse(file, dur.span, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
                    None
                } else if decl_needs_ui {
                    let message = format!(
                        "choose either `needs ui` on the task (foreground timer) or `{} {}` on the schedule (wall-clock timer with owed delivery), not both",
                        words::WITHIN,
                        dur.written()
                    );
                    self.refuse(file, dur.span, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
                    None
                } else if task_phone_flag {
                    let message = format!(
                        "a task that reads client state or declares `needs client` arms only on the client and cannot use `{} {}`: use `needs ui, client` for a client-side timer, or mirror the value into `state` via `change(...)` and use `{}` on a second task",
                        words::WITHIN,
                        dur.written(),
                        words::WITHIN
                    );
                    self.refuse(file, dur.span, ids::TASK_DEVICE_TIMER, message, ids::TASK_DEVICE_TIMER.remedy());
                    None
                } else if !duration_millis(&dur).is_some_and(|ms| (1..=primer_plan::limits::MAX_GOAL_WITHIN_MS).contains(&ms)) {
                    let message = format!(
                        "`{} {}` must be between `1ms` and `90d`",
                        words::WITHIN,
                        dur.written()
                    );
                    self.refuse(file, dur.span, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
                    None
                } else {
                    Some(dur)
                }
            } else {
                None
            };
            let otherwise = if let Some(else_name) = &written.otherwise {
                if within.is_none() {
                    if written.within.is_none() {
                        let message = format!(
                            "`{} {}` requires a finite `{} <duration>` window before it",
                            words::ELSE,
                            else_name.text,
                            words::WITHIN
                        );
                        self.refuse(file, else_name.span, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
                    }
                    None
                } else {
                    let else_expr = syn::Expr {
                        span: else_name.span,
                        kind: syn::ExprKind::Name(else_name.text.clone()),
                    };
                    self.task_action(&mut cx, &else_expr, true)
                }
            } else {
                None
            };
            if let (Some((read, in_when)), false) = (phone, matches!(schedule, Schedule::Change))
                && !decl_needs_client
                && !decl_needs_ui
                && written.within.is_none()
            {
                let name = self.phone_fact_name(read.fact);
                let message = format!(
                    "this task's {} reads `{name}`, which only the client knows; add `needs client` (or `needs ui, client`) on the task to arm this timer on the client",
                    if in_when { "`when`" } else { "key" }
                );
                let mut found = Raised::new(file, written.span, ids::TASK_DEVICE_TIMER, message, ids::TASK_DEVICE_TIMER.remedy());
                found.also.extend(self.phone_fact_declared(read.fact)); // unmetered: at most one
                self.raise(found);
            }
            let Some(action) = self.task_action(&mut cx, &written.action, true) else { continue };
            let action_needs_client = self
                .components
                .get(component)
                .and_then(|info| info.actions.get(action))
                .is_some_and(|work| work.home == Home::Client);
            let change_needs_client = matches!(schedule, Schedule::Change) && action_needs_client;
            // Judged at rest on the side that runs it while she is away in
            // an open Experience: the server, for a task that can run then.
            // Any other holds only while she is here, reads what only her
            // device knows, or is an immediate `change(...)` task whose action
            // needs `ui`/`device`, and her app is open whenever it can hold.
            let starts = self.reads_outside(component, &when, &mut outside).then_some(if TaskDecl::runs_while_away(only_here || change_needs_client, task_phone_flag) {
                Side::Server
            } else {
                Side::Client
            });
            if starts == Some(Side::Server) {
                self.needs_server = true;
            }
            if let (Some(at), None) = (written.once, starts) {
                let message = format!(
                    "`{}`'s `when` reads only what an Experience holds, so it never starts one, and `{}` limits how often one starts",
                    task.name.text,
                    words::ONCE
                );
                self.refuse(file, at, ids::ONCE_INSIDE, message, ids::ONCE_INSIDE.remedy());
            }
            let once = written.once.is_some() && starts.is_some();
            let mut need_core = declared_needs
                .as_ref()
                .map(crate::capabilities::CoreNeeds::from_declared)
                .unwrap_or_default();
            if only_here {
                need_core.ui = true;
            }
            if task_phone_flag {
                need_core.client = true;
            }
            let mut need_domain = BTreeSet::new();
            if let Some(declared) = &declared_needs {
                for cap in self.meter.each(declared.static_domain_ids()) {
                    need_domain.insert(cap);
                }
            }
            let mut cond_exprs: Vec<&out::Expr> = vec![&when];
            if let Some(key_expr) = &key {
                cond_exprs.push(key_expr);
            }
            self.exprs_needs(component, cond_exprs, Vec::new(), &mut need_core, &mut need_domain);
            if let Some(work) = self.components.get(component).and_then(|c| c.actions.get(action)) {
                need_core.merge(work.core_needs);
                if work.handing.presents() {
                    need_core.ui = true;
                }
                for cap in self.meter.each(&work.domain_needs) {
                    need_domain.insert(cap.clone());
                }
            }
            let needs = need_core.canonical_names(&need_domain);
            tasks.push(TaskDecl {
                span: task.span,
                name: task.name.clone(),
                when,
                key,
                schedule,
                action,
                only_here,
                phone: task_phone_flag,
                starts,
                once,
                waits,
                open,
                within,
                otherwise,
                needs_server: decl_needs_server,
                needs,
            });
            phones.push(phone);
        }
        if is_root
            && let Some(info) = self.components.get_mut(component)
        {
            info.tasks = tasks;
            info.task_phone = phones;
        }
    }

    /// Whether any argument of a removed `goal(...)` call is named `segment`.
    fn has_segment_argument(&self, arguments: &[syn::Argument]) -> bool {
        self.meter.charge(arguments.len());
        // unmetered: charged above, once for the list.
        arguments.iter().any(|arg| arg.name.as_ref().is_some_and(|n| n.text == words::SEGMENT))
    }

    /// Whether the send `send` is the shipped library's `name` at `path`.
    pub(super) fn is_shipped(&self, send: usize, (path, name): (&str, &str)) -> bool {
        self.sends.get(send).is_some_and(|info| {
            info.syntax.name.text == name && self.files.get(info.file).is_some_and(|file| file.shipped && file.path == path)
        })
    }

    /// A line beneath `if valid(E)` that sets `name`: every path held
    /// checked whose value is `name` or a part of it is set at `at`, from
    /// this line on (`submit.changed`), with the name it sets. The first
    /// line that sets it is the one kept.
    fn sets(&mut self, cx: &mut Cx<'a>, name: &syn::Name, at: Span) {
        let text = name.text.as_str();
        for checked in self.meter.each(cx.checked.iter_mut()) {
            // A path is charged as it is looked at: its length bounds the split.
            self.meter.charge(checked.path.len());
            let root = checked.path.split(words::DOT).next().unwrap_or_default(); // unmetered: charged above
            if root == text && checked.set.is_none() {
                checked.set = Some((at, name.span));
            }
        }
    }

    /// A call of `nuxie/responses`'s `submit` ([`crate::library::SUBMIT`]):
    /// one value of a declared shape, written as a name or a path
    /// (`submit.value`), judged before what the call hands its parameter
    /// with no type. A value of a shape with rules, its own or a shape's it
    /// holds as `valid` reads them, is submitted only beneath `if valid(`
    /// the same path `)` in this action (`submit.unchecked`), with no line
    /// between that sets it (`submit.changed`). A `submit` reads the
    /// shape's rules, as `valid` does. Whether the call goes on to be
    /// checked as any other send's: false when its value was refused here.
    fn submitted(&mut self, cx: &mut Cx<'a>, send: usize, at: Span, arguments: &'a [syn::Argument]) -> bool {
        if !self.is_shipped(send, crate::library::SUBMIT) {
            return true;
        }
        let (_, name) = crate::library::SUBMIT;
        let file = cx.file();
        let call = self.written_at(file, at).unwrap_or_default().to_string();
        let value = match arguments {
            [only] if only.name.as_ref().is_none_or(|given| given.text == SUBMIT_PARAMETER) => &only.value,
            _ => {
                let message = format!(
                    "`{call}`: `{name}` takes one value of a shape you declare, written as a name or a path, such as `{name}(answers)` where `{} answers: Intake`.",
                    words::STATE
                );
                self.refuse(file, at, ids::SUBMIT_VALUE, message, ids::SUBMIT_VALUE.remedy());
                return false;
            }
        };
        let written = self.written_at(file, value.span).unwrap_or_default().to_string();
        let before = self.refusals.len();
        let checked = self.expr(cx, value, None);
        if is_poison(&checked.ty) || self.refusals.len() > before {
            return false;
        }
        let path = path_key(value);
        let shape = match (&checked.ty, &path) {
            (Ty::Shape(shape), Some(_)) => shape.0,
            (Ty::Shape(shape), None) => {
                let then = if self.rules.ruled(shape.0) {
                    format!("then `{} {}(answers)` with `{name}(answers)` indented beneath it", words::IF, words::VALID)
                } else {
                    format!("then `{name}(answers)`")
                };
                let message = format!(
                    "`{call}`: `{name}` takes its value by a name, so the check above it reads the same value. Put it in a `{}` first, `{} answers = {written}`, {then}.",
                    words::LET,
                    words::LET
                );
                self.refuse(file, value.span, ids::SUBMIT_VALUE, message, ids::SUBMIT_VALUE.remedy());
                return false;
            }
            (Ty::Optional(inner), Some(_)) if matches!(**inner, Ty::Shape(_)) => {
                let ruled = matches!(&**inner, Ty::Shape(shape) if self.rules.ruled(shape.0));
                let named = case_name(&written);
                let beneath = if ruled {
                    format!("`{} {}({named})` beneath it and `{name}({named})` beneath that", words::IF, words::VALID)
                } else {
                    format!("`{name}({named})` beneath it")
                };
                let message = format!(
                    "`{written}` may be `{none}`, and `{name}` takes a value. Write `{} {written}` on the line above, then `{} {}({named})` with {beneath}, and `{} {none}` with what to do when there is none.",
                    words::MATCH,
                    words::CASE,
                    words::SOME,
                    words::CASE,
                    none = words::NONE
                );
                self.refuse(file, value.span, ids::SUBMIT_VALUE, message, ids::SUBMIT_VALUE.remedy());
                return false;
            }
            (ty, _) => {
                let shown = self.show(ty);
                let message = format!(
                    "`{call}`: `{written}` has the type `{shown}`, and `{name}` takes one value of a shape you declare. Hold the person's answers in a state of a shape, such as `{} answers: Intake`, and write `{name}(answers)`.",
                    words::STATE
                );
                self.refuse(file, value.span, ids::SUBMIT_VALUE, message, ids::SUBMIT_VALUE.remedy());
                return false;
            }
        };
        // The whole shape's rules are read, and those of every shape it holds.
        self.rules.submitted(shape);
        if !self.rules.ruled(shape) {
            return true;
        }
        let Some(path) = path else { return true };
        let mut held = false;
        let mut set = None;
        for checked in self.meter.each(&cx.checked) {
            self.meter.charge(checked.path.len());
            if checked.path == path {
                match checked.set {
                    None => held = true,
                    Some(line) => set = Some(line),
                }
            }
        }
        let shape_name = self.shapes.get(shape).map_or(String::new(), |info| info.syntax.name.text.clone());
        let plain = format!("`{} {}({written})` on the line above, with `{call}` indented beneath it", words::IF, words::VALID);
        match (held, set) {
            (true, _) => {}
            (false, Some((line, set_name))) => {
                let line_text = self.written_at(file, line).unwrap_or_default().to_string();
                let message = format!(
                    "`{line_text}` sets `{written}` after `{} {}({written})` and before `{call}`, so what is sent is not what was checked. Set it after `{call}`, or write {plain}.",
                    words::IF,
                    words::VALID
                );
                let mut found = Raised::new(file, at, ids::SUBMIT_CHANGED, message, ids::SUBMIT_CHANGED.remedy());
                found.also.push(Seen { file, at: set_name, note: format!("`{written}` is set here, after its check") });
                self.raise(found);
            }
            (false, None) => {
                let message = format!("`{shape_name}` has rules, and `{call}` is not beneath a check of `{written}` in this action. Write {plain}.");
                self.refuse(file, at, ids::SUBMIT_UNCHECKED, message, ids::SUBMIT_UNCHECKED.remedy());
            }
        }
        true
    }

    /// Catches passing a `nuxie/media` `Audio` record directly to `nux/audio`'s
    /// `play_audio` or `stop_audio` instead of `.address`, giving a targeted fix.
    fn audio_send_shape_check(&mut self, cx: &mut Cx<'a>, send: usize, arguments: &'a [syn::Argument]) -> bool {
        let send_name = if self.is_shipped(send, crate::library::PLAY_AUDIO) {
            crate::library::PLAY_AUDIO.1
        } else if self.is_shipped(send, crate::library::STOP_AUDIO) {
            crate::library::STOP_AUDIO.1
        } else {
            return true;
        };
        let src_arg = self
            .meter
            .each(arguments)
            .find(|arg| arg.name.as_ref().is_some_and(|n| n.text == "src"))
            .or_else(|| arguments.first().filter(|arg| arg.name.is_none()));
        let Some(src_arg) = src_arg else {
            return true;
        };
        let before = self.refusals.len();
        let checked = self.expr(cx, &src_arg.value, None);
        if self.refusals.len() > before {
            self.refusals.truncate(before);
            return true;
        }
        let is_audio_record = self.is_media_audio_shape(&checked.ty)
            || matches!(&checked.ty, Ty::Optional(inner) if self.is_media_audio_shape(inner));
        if !is_audio_record {
            return true;
        }
        let file = cx.file();
        let label = self.written_at(file, src_arg.value.span).unwrap_or("clip");
        let message = format!(
            "`{send_name}` takes an audio path string, and `{label}` is an `Audio`: write `{send_name}(src={label}.address)`."
        );
        self.refuse(file, src_arg.value.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
        false
    }

    /// `once` written where it does not limit how often an Experience
    /// starts: around a timed schedule's action, or as a line of an action
    /// (`once.inside`).
    fn once_inside(&mut self, cx: &Cx<'a>, at: Span) {
        let message = format!("`{}` here would run inside an Experience, and it limits how often one starts", words::ONCE);
        self.refuse(cx.file(), at, ids::ONCE_INSIDE, message, ids::ONCE_INSIDE.remedy());
    }

    /// A task's key: a string, a number, a boolean or an enum value
    /// (`task.key_type`) that reads something that can change
    /// (`task.key_fixed`).
    fn task_key(&mut self, cx: &mut Cx<'a>, key: &'a syn::Expr) -> out::Expr {
        let value = self.expr(cx, key, None);
        if is_poison(&value.ty) {
            return value;
        }
        if !matches!(value.ty, Ty::Number | Ty::Boolean | Ty::Text | Ty::Enum(_)) {
            let message = format!("this key is {}, and a task's key is a string, a number, a boolean or an enum value", self.show(&value.ty));
            self.refuse(cx.file(), value.span, ids::TASK_KEY_TYPE, message, ids::TASK_KEY_TYPE.remedy());
        } else if self.unfixed(&value, false).is_none() {
            let message = "this key reads nothing that changes, so it never starts the task again".to_string();
            self.refuse(cx.file(), value.span, ids::TASK_KEY_FIXED, message, ids::TASK_KEY_FIXED.remedy());
        }
        value
    }

    /// The action a task's schedule names: an action of the component that
    /// takes nothing (`task.action`). It runs later, so it is checked in a
    /// context of its own ([`Checker::later`]).
    fn task_action(&mut self, caller: &mut Cx<'a>, value: &syn::Expr, is_root: bool) -> Option<usize> {
        let cx = self.later(caller.site());
        let runs = self.runnable(&cx, value, false, false, Offer::Task(is_root));
        caller.server |= cx.server;
        match runs? {
            Runnable::Action(action) => Some(action),
            // Refused by `runnable` ([`request_refused`]).
            Runnable::Request(_) | Runnable::Prop(_) => None,
        }
    }

    /// A task's waiting condition: its `when` as a step can read it while
    /// the task waits, with each part no step can foresee given the answer
    /// that helps. The one place the rule is written; the machine reads the
    /// result (the plan format, Tasks).
    ///
    /// A part reads a fact when it reads one as it is
    /// ([`Checker::reads_bare_fact`]): `here`, a resource, a count or a
    /// fact, itself or through a derive or a fact. `since` of anything is a clock part,
    /// whatever it is handed, a fact included, and is kept as written: so
    /// `since(seen_at) < 2h` closes once two hours have passed, and
    /// `away >= 3d`, a derive over `since(last_seen)`, is kept and, once
    /// true, stays true. A `match` reads what it matched where its case
    /// names are read, so `since(t)` in `case some(t)` is a clock part
    /// too, and a `case some(t)` that never reads `t` reads whether the
    /// value is there, a read of it as it is. What a resource asked holds
    /// is not a fact: it is a call's answer, below.
    ///
    /// The reading walks down from `when`, carrying which answer helps it
    /// come true, through the nodes where that is known:
    ///
    /// - `and` and `or` carry it to both sides, and `not` turns it round;
    /// - a comparison of a boolean with `true` or `false` written out
    ///   carries it to the other side, turned round for `== false` and
    ///   `!= true`;
    /// - `match x { ... }` carries it into each case when `x` reads no
    ///   fact and no call's answer;
    /// - `c ? a : b` carries it into both branches when `c` reads
    ///   neither.
    ///
    /// A node it reaches that reads neither is kept as written. Any other
    /// node it reaches that reads one is a fact part as a whole: the
    /// smallest boolean part that holds the read, so a comparison, a sum, a
    /// call or a field with a fact inside, a `match` whose subject reads
    /// one, and an `if` whose condition reads one. A fact part is replaced by `true`
    /// where `true` helps (under an even number of turns) and `false` where
    /// `false` does, and `and`, `or`, `not` and `if` over what is then
    /// written out are worked out. So a `when` that reads no fact is its
    /// own waiting condition, and `ready and here` waits on `ready`.
    ///
    /// A call part is the smallest boolean part that reads no fact and
    /// reads a call's answer: a mutation's answer, `pending`, `failed` or
    /// failure, or a resource the program asks, its answer or status
    /// ([`Checker::open_calls`]), a `since` inside it or not. It has no
    /// answer while that send or ask is out, so it becomes `pending(m) ? h :
    /// part`, `h` the answer that helps, one `pending` for
    /// each call it reads joined by `or`: for a mutation a send out or
    /// waiting its turn, for a resource an ask out or owed. So `checked !=
    /// none` waits on `pending(checked) ? true : checked != none`,
    /// false at the start.
    ///
    /// Beside it, the condition the machine runs at the start to judge
    /// whether the task is standing: each fact part given the answer that
    /// helps as here, each call part as written, with no `pending`, and
    /// each clock part given the answer that helps ([`Checker::opened`]).
    /// The checker works out no value; the plan's writer asks the machine
    /// (`standing` in `emit`). What each derive reads is settled once for
    /// all the root's tasks ([`Walks`]).
    fn waiting_condition(&self, root: usize, when: &out::Expr, walks: &mut Walks) -> (out::Expr, out::Expr) {
        let waits = self.helped(root, when, true, true, walks);
        let as_written = self.helped(root, when, true, false, walks);
        let judged = self.opened(root, &as_written, true, walks);
        (waits, judged)
    }

    /// `condition` with each clock part, the smallest boolean part that
    /// reads `since` ([`Checker::reads_clock`]), given `helps` or its turn,
    /// walked down as [`Checker::helped`] walks. A `match` whose subject
    /// reads a host fact is never kept in `task.open` (which the machine
    /// judges at start without a world): its opened cases are folded with
    /// `or` where `helps` is true and `and` where false. Charges one unit
    /// a node.
    fn opened(&self, root: usize, condition: &out::Expr, helps: bool, walks: &mut Walks) -> out::Expr {
        if !self.meter.charge(1) {
            return condition.clone();
        }
        let written = |value: bool| written_out(condition.span, value);
        match &condition.kind {
            out::ExprKind::Not(inner) => not(condition.span, self.opened(root, inner, !helps, walks)),
            out::ExprKind::Binary { operator: syn::Operator::And, left, right } => {
                both(condition.span, true, self.opened(root, left, helps, walks), self.opened(root, right, helps, walks))
            }
            out::ExprKind::Binary { operator: syn::Operator::Or, left, right } => {
                both(condition.span, false, self.opened(root, left, helps, walks), self.opened(root, right, helps, walks))
            }
            out::ExprKind::Binary { operator: operator @ (syn::Operator::Equal | syn::Operator::NotEqual), left, right }
                if left.ty == Ty::Boolean && right.ty == Ty::Boolean =>
            {
                if !self.reads_clock(root, condition, &mut walks.clock) {
                    return condition.clone();
                }
                let (side, value) = match (&left.kind, &right.kind) {
                    (_, out::ExprKind::Boolean(value)) => (left, *value),
                    (out::ExprKind::Boolean(value), _) => (right, *value),
                    _ => return written(helps),
                };
                let turned = value == (*operator == syn::Operator::NotEqual);
                if turned { not(condition.span, self.opened(root, side, !helps, walks)) } else { self.opened(root, side, helps, walks) }
            }
            out::ExprKind::Match { value, cases } if !self.reads_clock(root, value, &mut walks.clock) => {
                let opened_cases: Vec<out::Case> = self
                    .meter
                    .each(cases)
                    .map(|case| out::Case { span: case.span, pattern: case.pattern.clone(), value: self.opened(root, &case.value, helps, walks), declares: case.declares, bindings: case.bindings.clone() })
                    .collect();
                if let Some(out::ExprKind::Boolean(first)) = opened_cases.first().map(|case| &case.value.kind)
                    && opened_cases.iter().all(|case| matches!(case.value.kind, out::ExprKind::Boolean(b) if b == *first)) // unmetered: the cases charged above
                {
                    return written(*first);
                }
                if self.reads_bare_fact(root, value, &mut walks.bare) {
                    return opened_cases
                        .into_iter() // unmetered: the cases charged above
                        .map(|case| case.value)
                        .reduce(|left, right| both(condition.span, !helps, left, right))
                        .unwrap_or_else(|| written(helps));
                }
                out::Expr { span: condition.span, ty: Ty::Boolean, kind: out::ExprKind::Match { value: value.clone(), cases: opened_cases } }
            }
            out::ExprKind::If { condition: test, then, otherwise } if !self.reads_clock(root, test, &mut walks.clock) => {
                let then = self.opened(root, then, helps, walks);
                let otherwise = self.opened(root, otherwise, helps, walks);
                match (&then.kind, &otherwise.kind) {
                    (out::ExprKind::Boolean(a), out::ExprKind::Boolean(b)) if a == b => written(*a),
                    _ => out::Expr {
                        span: condition.span,
                        ty: Ty::Boolean,
                        kind: out::ExprKind::If { condition: test.clone(), then: Box::new(then), otherwise: Box::new(otherwise) },
                    },
                }
            }
            _ if self.reads_clock(root, condition, &mut walks.clock) => written(helps),
            _ => condition.clone(),
        }
    }

    /// Whether `value`, in the root, reads `since`, itself or through a
    /// derive, a derive outside any component or a function's body,
    /// however far down: each settled once for the walk, as the other
    /// walks settle them ([`Checker::settled_by`]).
    fn reads_clock(&self, root: usize, value: &out::Expr, clock: &mut Prepared<Clock>) -> bool {
        self.settled_by(root, value, clock, Self::clock_read).0
    }

    /// One value's walk for [`Checker::reads_clock`]: a derive, fact or
    /// function body is read as settled ([`Checker::walked`]). One node
    /// costs a unit.
    fn clock_read(&self, root: usize, value: &out::Expr, walk: &mut Prepared<Clock>) -> Clock {
        if !self.meter.charge(1) {
            return Clock(false);
        }
        let any = |checker: &Self, values: &mut dyn Iterator<Item = &out::Expr>, walk: &mut Prepared<Clock>| {
            for value in values { // unmetered: each charges in `clock_read`
                if checker.clock_read(root, value, walk).0 {
                    return Clock(true);
                }
            }
            Clock(false)
        };
        match &value.kind {
            out::ExprKind::Number(_)
            | out::ExprKind::Boolean(_)
            | out::ExprKind::Text(_)
            | out::ExprKind::None
            | out::ExprKind::Duration(_)
            | out::ExprKind::Refused => Clock(false),
            out::ExprKind::Template(parts) => {
                let mut values = self.meter.each(parts.iter()).filter_map(|part| match part {
                    out::Part::Text(_) => None,
                    out::Part::Value(value) => Some(value),
                });
                any(self, &mut values, walk)
            }
            out::ExprKind::List(items) => any(self, &mut self.meter.each(items.iter()), walk),
            out::ExprKind::Read(read) => match read {
                out::Read::Derive(index) => Self::walked(Walked::Derive(*index), walk),
                out::Read::Fact(fact) => Self::walked(Walked::Fact(fact.0), walk),
                out::Read::Matched(id) => self.walked_matched(*id, walk),
                out::Read::Prop(_)
                | out::Read::State(_)
                | out::Read::Parameter(_)
                | out::Read::Resource(_)
                | out::Read::Value { .. }
                | out::Read::AppOpen
                | out::Read::Mutation(_)
                | out::Read::Asked(_)
                | out::Read::Let(_) => Clock(false),
            },
            out::ExprKind::Field { of, .. }
            | out::ExprKind::Unwrap(of)
            | out::ExprKind::Not(of)
            | out::ExprKind::Negative(of)
            | out::ExprKind::IsVariant { value: of, .. }
            | out::ExprKind::As(of)
            | out::ExprKind::Given { value: of, .. } => self.clock_read(root, of, walk),
            out::ExprKind::Index { of: first, index: second } | out::ExprKind::Binary { left: first, right: second, .. } => {
                any(self, &mut [&**first, &**second].into_iter(), walk) // unmetered: two nodes, each charged in `clock_read`
            }
            out::ExprKind::If { condition, then, otherwise } => any(self, &mut [&**condition, &**then, &**otherwise].into_iter(), walk), // unmetered: three nodes, each charged in `clock_read`
            out::ExprKind::Match { value, cases } => {
                let mut values = std::iter::once(value.as_ref()).chain(self.meter.each(cases.iter()).map(|case| &case.value));
                any(self, &mut values, walk)
            }
            out::ExprKind::Call(call) => match call {
                out::Call::Since(_) => Clock(true),
                out::Call::Env(_) | out::Call::HasSlot(_) => Clock(false),
                out::Call::Valid { of, .. }
                | out::Call::Problem { of, .. }
                | out::Call::BuiltinLength(of)
                | out::Call::BuiltinAbs(of)
                | out::Call::BuiltinParseInt(of)
                | out::Call::BuiltinParseNumber(of)
                | out::Call::BuiltinRound { value: of, .. }
                | out::Call::BuiltinSum { list: of, .. }
                | out::Call::BuiltinSortBy { list: of, .. } => self.clock_read(root, of, walk),
                out::Call::BuiltinParseDigits { text, width } => {
                    Clock(self.clock_read(root, text, walk).0 || self.clock_read(root, width, walk).0)
                }
                out::Call::BuiltinMap { list, body, .. }
                | out::Call::BuiltinFilter { list, body, .. }
                | out::Call::BuiltinFind { list, body, .. }
                | out::Call::BuiltinAny { list, body, .. }
                | out::Call::BuiltinAll { list, body, .. }
                | out::Call::BuiltinCount { list, body, .. } => {
                    Clock(self.clock_read(root, list, walk).0 || self.clock_read(root, body, walk).0)
                }
                out::Call::BuiltinContains { list, value }
                | out::Call::BuiltinRemove { list, value }
                | out::Call::BuiltinAppend { list, value }
                | out::Call::BuiltinToggle { list, value } => {
                    Clock(self.clock_read(root, list, walk).0 || self.clock_read(root, value, walk).0)
                }
                out::Call::Shape { spread, fields, .. } => {
                    let mut exprs = spread.as_deref().into_iter().chain(self.meter.each(fields.iter()).filter_map(out::ShapeField::explicit));
                    any(self, &mut exprs, walk)
                }
                out::Call::TaggedVariant { arguments, .. } => any(self, &mut self.meter.each(arguments.iter()), walk),
                out::Call::Function { function, arguments } => {
                    if Self::walked(Walked::Function(function.0), walk).0 {
                        return Clock(true);
                    }
                    any(self, &mut self.meter.each(arguments.iter()).map(|argument| &argument.value), walk)
                }
                // A router is a value handed on: what a call on one reads
                // is what its router, its location and a path's values
                // read.
                out::Call::Router(_) => {
                    let mut found = false;
                    value.each_part(&mut |part| {
                        if !found {
                            found = self.clock_read(root, part, walk).0;
                        }
                    });
                    Clock(found)
                }
                out::Call::Pending(_)
                | out::Call::Failed(_)
                | out::Call::Failure(_)
                | out::Call::ReadPending(_)
                | out::Call::ReadFailed(_)
                | out::Call::ReadFailure(_)
                | out::Call::Current(_) => Clock(false),
            },
        }
    }

    /// `condition` with each fact part replaced by `helps` or its turn, as
    /// [`Checker::waiting_condition`] says, and with `wrap` each call part
    /// made `if pending(...)` the answer that helps; without, a call part is
    /// kept as written. Charges one unit a node.
    fn helped(&self, root: usize, condition: &out::Expr, helps: bool, wrap: bool, walks: &mut Walks) -> out::Expr {
        if !self.meter.charge(1) {
            return condition.clone();
        }
        let fact = self.reads_bare_fact(root, condition, &mut walks.bare);
        let open = if fact || !wrap { Calls::default() } else { self.open_calls(root, condition, &mut walks.calls) };
        if !fact && open.is_empty() {
            return condition.clone();
        }
        let written = |value: bool| written_out(condition.span, value);
        // The smallest part: a fact part given the answer that helps, a
        // call part that answer while its calls are out.
        let part = |helps: bool| if fact { written(helps) } else { open_while(condition, &open, helps, &self.meter) };
        match &condition.kind {
            out::ExprKind::Not(inner) => not(condition.span, self.helped(root, inner, !helps, wrap, walks)),
            out::ExprKind::Binary { operator: syn::Operator::And, left, right } => {
                both(condition.span, true, self.helped(root, left, helps, wrap, walks), self.helped(root, right, helps, wrap, walks))
            }
            out::ExprKind::Binary { operator: syn::Operator::Or, left, right } => {
                both(condition.span, false, self.helped(root, left, helps, wrap, walks), self.helped(root, right, helps, wrap, walks))
            }
            out::ExprKind::Binary { operator: operator @ (syn::Operator::Equal | syn::Operator::NotEqual), left, right }
                if left.ty == Ty::Boolean && right.ty == Ty::Boolean =>
            {
                let (side, value) = match (&left.kind, &right.kind) {
                    (_, out::ExprKind::Boolean(value)) => (left, *value),
                    (out::ExprKind::Boolean(value), _) => (right, *value),
                    _ => return part(helps),
                };
                // `x == true` is `x`; `x == false` and `x != true` are
                // `not x`.
                let turned = value == (*operator == syn::Operator::NotEqual);
                if turned {
                    not(condition.span, self.helped(root, side, !helps, wrap, walks))
                } else {
                    self.helped(root, side, helps, wrap, walks)
                }
            }
            // A `match` on a value read as it is: each case's value is
            // given the answer that helps, as an `if`'s two are.
            out::ExprKind::Match { value, cases } if self.settled_now(root, value, wrap, walks) => {
                let cases: Vec<out::Case> = self
                    .meter
                    .each(cases)
                    .map(|case| out::Case { span: case.span, pattern: case.pattern.clone(), value: self.helped(root, &case.value, helps, wrap, walks), declares: case.declares, bindings: case.bindings.clone() })
                    .collect();
                if let Some(out::ExprKind::Boolean(first)) = cases.first().map(|case| &case.value.kind)
                    && cases.iter().all(|case| matches!(case.value.kind, out::ExprKind::Boolean(b) if b == *first)) // unmetered: the cases charged above
                {
                    return written(*first);
                }
                out::Expr { span: condition.span, ty: Ty::Boolean, kind: out::ExprKind::Match { value: value.clone(), cases } }
            }
            out::ExprKind::If { condition: test, then, otherwise } if self.settled_now(root, test, wrap, walks) => {
                let then = self.helped(root, then, helps, wrap, walks);
                let otherwise = self.helped(root, otherwise, helps, wrap, walks);
                match (&then.kind, &otherwise.kind) {
                    (out::ExprKind::Boolean(a), out::ExprKind::Boolean(b)) if a == b => written(*a),
                    _ => out::Expr {
                        span: condition.span,
                        ty: Ty::Boolean,
                        kind: out::ExprKind::If { condition: test.clone(), then: Box::new(then), otherwise: Box::new(otherwise) },
                    },
                }
            }
            _ => part(helps),
        }
    }

    /// Whether `value` reads no fact and, with `wrap`, no call's answer, so
    /// a step can read it as it is while the task waits.
    fn settled_now(&self, root: usize, value: &out::Expr, wrap: bool, walks: &mut Walks) -> bool {
        !self.reads_bare_fact(root, value, &mut walks.bare) && (!wrap || self.open_calls(root, value, &mut walks.calls).is_empty())
    }

    /// The calls whose answers `value`, in the root, reads, itself or
    /// through a derive however far down, each derive settled once for the
    /// walk ([`Checker::settled_by`]): each mutation whose answer,
    /// `pending`, `failed` or failure it reads, and each resource it asks
    /// whose answer, `pending`, `failed`, failure or `current` it reads.
    /// A fact's and a function's bodies cannot name the root's calls, and
    /// are not walked.
    fn open_calls(&self, root: usize, value: &out::Expr, calls: &mut Prepared<Calls>) -> Calls {
        self.settled_by(root, value, calls, Self::calls_read)
    }

    /// One value's walk for [`Checker::open_calls`]: a derive is read as
    /// settled, lent and not copied ([`Checker::walked_known`]).
    fn calls_read(&self, root: usize, value: &out::Expr, walk: &mut Prepared<Calls>) -> Calls {
        let mut found = Calls::default();
        self.calls_into(root, value, walk, &mut found);
        found
    }

    /// The calls `value` reads, into `found`. One node costs a unit.
    fn calls_into(&self, root: usize, value: &out::Expr, walk: &mut Prepared<Calls>, found: &mut Calls) {
        if !self.meter.charge(1) {
            return;
        }
        match &value.kind {
            out::ExprKind::Number(_)
            | out::ExprKind::Boolean(_)
            | out::ExprKind::Text(_)
            | out::ExprKind::None
            | out::ExprKind::Duration(_)
            | out::ExprKind::Refused => {}
            out::ExprKind::Template(parts) => {
                for part in self.meter.each(parts.iter()) {
                    if let out::Part::Value(value) = part {
                        self.calls_into(root, value, walk, found);
                    }
                }
            }
            out::ExprKind::List(items) => {
                for item in self.meter.each(items.iter()) {
                    self.calls_into(root, item, walk, found);
                }
            }
            out::ExprKind::Read(read) => match read {
                out::Read::Mutation(index) => found.add(Open::Mutation(*index), max_calls_for_budget(self.budget), &self.meter),
                // A count is never asked, so nothing is out for it.
                out::Read::Asked(index) if self.is_count_read(root, *index) => {}
                out::Read::Asked(index) => found.add(Open::Read(*index), max_calls_for_budget(self.budget), &self.meter),
                out::Read::Derive(index) => {
                    if let Some(known) = Self::walked_known(Walked::Derive(*index), walk) {
                        found.join(known, max_calls_for_budget(self.budget), &self.meter); // unmetered: `join` charges the size it copies
                    }
                }
                out::Read::Matched(id) => {
                    if self.matched_subject(*id).is_some()
                        && let Some(known) = Self::walked_known(Walked::Matched(*id), walk)
                    {
                        found.join(known, max_calls_for_budget(self.budget), &self.meter); // unmetered: `join` charges the size it copies
                    }
                }
                out::Read::Prop(_)
                | out::Read::State(_)
                | out::Read::Parameter(_)
                | out::Read::Fact(_)
                | out::Read::Resource(_)
                | out::Read::Value { .. }
                | out::Read::AppOpen
                | out::Read::Let(_) => {}
            },
            out::ExprKind::Field { of, .. }
            | out::ExprKind::Unwrap(of)
            | out::ExprKind::Not(of)
            | out::ExprKind::Negative(of)
            | out::ExprKind::IsVariant { value: of, .. }
            | out::ExprKind::As(of)
            | out::ExprKind::Given { value: of, .. } => {
                self.calls_into(root, of, walk, found);
            }
            out::ExprKind::Index { of: first, index: second } | out::ExprKind::Binary { left: first, right: second, .. } => {
                self.calls_into(root, first, walk, found);
                self.calls_into(root, second, walk, found);
            }
            out::ExprKind::If { condition, then, otherwise } => {
                self.calls_into(root, condition, walk, found);
                self.calls_into(root, then, walk, found);
                self.calls_into(root, otherwise, walk, found);
            }
            out::ExprKind::Match { value, cases } => {
                self.calls_into(root, value, walk, found);
                for case in self.meter.each(cases.iter()) {
                    self.calls_into(root, &case.value, walk, found);
                }
            }
            out::ExprKind::Call(call) => match call {
                out::Call::Shape { spread, fields, .. } => {
                    if let Some(base) = spread.as_deref() {
                        self.calls_into(root, base, walk, found);
                    }
                    for field in self.meter.each(fields.iter()) {
                        if let out::ShapeField::Explicit(expr) = field {
                            self.calls_into(root, expr, walk, found);
                        }
                    }
                }
                out::Call::TaggedVariant { arguments, .. } => {
                    for arg in self.meter.each(arguments.iter()) {
                        self.calls_into(root, arg, walk, found);
                    }
                }
                out::Call::Function { arguments, .. } => {
                    for argument in self.meter.each(arguments.iter()) {
                        self.calls_into(root, &argument.value, walk, found);
                    }
                }
                out::Call::Since(of)
                | out::Call::Valid { of, .. }
                | out::Call::Problem { of, .. }
                | out::Call::BuiltinLength(of)
                | out::Call::BuiltinAbs(of)
                | out::Call::BuiltinParseInt(of)
                | out::Call::BuiltinParseNumber(of)
                | out::Call::BuiltinRound { value: of, .. }
                | out::Call::BuiltinSum { list: of, .. }
                | out::Call::BuiltinSortBy { list: of, .. } => self.calls_into(root, of, walk, found),
                out::Call::BuiltinParseDigits { text, width } => {
                    self.calls_into(root, text, walk, found);
                    self.calls_into(root, width, walk, found);
                }
                out::Call::BuiltinMap { list, body, .. }
                | out::Call::BuiltinFilter { list, body, .. }
                | out::Call::BuiltinFind { list, body, .. }
                | out::Call::BuiltinAny { list, body, .. }
                | out::Call::BuiltinAll { list, body, .. }
                | out::Call::BuiltinCount { list, body, .. } => {
                    self.calls_into(root, list, walk, found);
                    self.calls_into(root, body, walk, found);
                }
                out::Call::BuiltinContains { list, value }
                | out::Call::BuiltinRemove { list, value }
                | out::Call::BuiltinAppend { list, value }
                | out::Call::BuiltinToggle { list, value } => {
                    self.calls_into(root, list, walk, found);
                    self.calls_into(root, value, walk, found);
                }
                out::Call::Pending(index) | out::Call::Failed(index) | out::Call::Failure(index) => {
                    found.add(Open::Mutation(*index), max_calls_for_budget(self.budget), &self.meter);
                }
                out::Call::ReadPending(index) | out::Call::ReadFailed(index) | out::Call::ReadFailure(index) | out::Call::Current(index) => {
                    found.add(Open::Read(*index), max_calls_for_budget(self.budget), &self.meter);
                }
                out::Call::Env(_) | out::Call::HasSlot(_) => {}
                // A router is a value handed on: the calls a call on one
                // reads are those its router, its location and a path's
                // values read.
                out::Call::Router(_) => value.each_part(&mut |part| self.calls_into(root, part, walk, found)),
            },
        }
    }

    /// Whether `condition` can be true only while the person is here, so a
    /// task armed while it holds cannot come due while they are away:
    /// `here` itself, or an `and` with a side that is so, however written
    /// in brackets (the tree keeps none). An `or`, `not here`, and anything
    /// else can be true while they are away. A derive or a function is not
    /// followed to find a `here` inside it: only what the condition itself
    /// writes counts (PROVISIONAL, UNIV-6445). Walked iteratively so nested
    /// `match` subjects never deepen the call stack. Charges one unit a node.
    fn only_while_here(&self, condition: &out::Expr) -> bool {
        let mut work = vec![condition];
        while let Some(expr) = work.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            match &expr.kind {
                out::ExprKind::Read(read) => match read {
                    out::Read::AppOpen => return true,
                    out::Read::Matched(id) => {
                        if let Some(subject) = self.matched_subject(*id) {
                            work.push(subject);
                        }
                    }
                    out::Read::Prop(_)
                    | out::Read::State(_)
                    | out::Read::Derive(_)
                    | out::Read::Parameter(_)
                    | out::Read::Fact(_)
                    | out::Read::Resource(_)
                    | out::Read::Value { .. }
                    | out::Read::Mutation(_)
                    | out::Read::Asked(_)
                    | out::Read::Let(_) => {}
                },
                out::ExprKind::Binary { operator: syn::Operator::And, left, right } => {
                    work.push(right);
                    work.push(left);
                }
                _ => {}
            }
        }
        false
    }

    /// Whether `condition` holds whenever `app.open` is true (`app.open`,
    /// `app.open or x`, `app.open == true`, `app.open != false`, or `not y`
    /// where `y` only holds while away). Used by `only_while_away` to apply
    /// De Morgan's law safely without confusing `not (app.open and ready)`
    /// with absence.
    fn holds_when_here(&self, condition: &out::Expr) -> bool {
        let mut work = vec![condition];
        while let Some(expr) = work.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            match &expr.kind {
                out::ExprKind::Read(out::Read::AppOpen) => return true,
                out::ExprKind::Binary { operator: syn::Operator::Or, left, right } => {
                    work.push(right);
                    work.push(left);
                }
                out::ExprKind::Binary { operator: syn::Operator::Equal, left, right } => {
                    if (matches!(left.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(right.kind, out::ExprKind::Boolean(true)))
                        || (matches!(right.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(left.kind, out::ExprKind::Boolean(true)))
                    {
                        return true;
                    }
                }
                out::ExprKind::Binary { operator: syn::Operator::NotEqual, left, right } => {
                    if (matches!(left.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(right.kind, out::ExprKind::Boolean(false)))
                        || (matches!(right.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(left.kind, out::ExprKind::Boolean(false)))
                    {
                        return true;
                    }
                }
                out::ExprKind::Not(inner) if self.only_while_away(inner) => return true,
                _ => {}
            }
        }
        false
    }

    /// Whether `condition` can hold only while `app.open` is false (`not app.open`,
    /// `not (app.open or x)`, `app.open == false`, `app.open != true`, or an
    /// `and` with such a side).
    fn only_while_away(&self, condition: &out::Expr) -> bool {
        let mut work = vec![condition];
        while let Some(expr) = work.pop() {
            if !self.meter.charge(1) {
                return false;
            }
            match &expr.kind {
                out::ExprKind::Not(inner) if self.holds_when_here(inner) => return true,
                out::ExprKind::Binary { operator: syn::Operator::Equal, left, right } => {
                    if (matches!(left.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(right.kind, out::ExprKind::Boolean(false)))
                        || (matches!(right.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(left.kind, out::ExprKind::Boolean(false)))
                    {
                        return true;
                    }
                }
                out::ExprKind::Binary { operator: syn::Operator::NotEqual, left, right } => {
                    if (matches!(left.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(right.kind, out::ExprKind::Boolean(true)))
                        || (matches!(right.kind, out::ExprKind::Read(out::Read::AppOpen)) && matches!(left.kind, out::ExprKind::Boolean(true)))
                    {
                        return true;
                    }
                }
                out::ExprKind::Binary { operator: syn::Operator::And, left, right } => {
                    work.push(right);
                    work.push(left);
                }
                _ => {}
            }
        }
        false
    }

    /// Collects core and domain capabilities required by any `resource`,
    /// `refresh`, or asked `source` read (including status calls, arguments,
    /// and `when` guards) inside `steps`, following derives, facts, and helper
    /// function bodies once each.
    fn steps_expr_needs(
        &self,
        component: usize,
        steps: &[Step],
        core: &mut crate::capabilities::CoreNeeds,
        domain: &mut BTreeSet<String>,
    ) {
        let mut expr_stack: Vec<&out::Expr> = Vec::new();
        let mut read_queue: Vec<usize> = Vec::new();
        let mut step_stack: Vec<&Step> = self.meter.each(steps.iter()).collect();
        while let Some(step) = step_stack.pop() {
            if !self.meter.charge(1) {
                return;
            }
            match step {
                Step::Assign { value, .. } | Step::Let { value, .. } => expr_stack.push(value),
                Step::If { condition, then, otherwise, .. } => {
                    expr_stack.push(condition);
                    step_stack.extend(self.meter.each(then.iter()));
                    step_stack.extend(self.meter.each(otherwise.iter().flatten()));
                }
                Step::Match { subject, cases, .. } => {
                    expr_stack.push(subject);
                    for case in self.meter.each(cases) {
                        step_stack.extend(self.meter.each(case.steps.iter()));
                    }
                }
                Step::Haptic { preset, intensity, .. } => {
                    expr_stack.push(preset);
                    if let Some(intensity) = intensity {
                        expr_stack.push(intensity);
                    }
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    for arg in self.meter.each(arguments) {
                        expr_stack.push(&arg.value);
                    }
                }
                Step::Action { arguments, .. } | Step::Prop { arguments, .. } => {
                    for arg in self.meter.each(arguments) {
                        expr_stack.push(arg);
                    }
                }
                Step::Refresh { read, .. } => read_queue.push(*read),
                Step::Request { .. } | Step::Clear { .. } | Step::Fire { .. } => {}
            }
        }
        self.exprs_needs(component, expr_stack, read_queue, core, domain);
    }

    /// Walks expressions and asked-resource indices to collect core and domain
    /// capabilities from resources, asked sources (including their arguments
    /// and `when` guards), derives, facts, and helper functions.
    fn exprs_needs<'e>(
        &'e self,
        component: usize,
        mut expr_stack: Vec<&'e out::Expr>,
        mut read_queue: Vec<usize>,
        core: &mut crate::capabilities::CoreNeeds,
        domain: &mut BTreeSet<String>,
    ) {
        let comp = self.components.get(component);
        let mut seen_reads = vec![false; comp.map_or(0, |c| c.reads.len())]; // unmetered: bounded by component reads
        let mut seen_derives = vec![false; comp.map_or(0, |c| c.derive_values.len())]; // unmetered: bounded by component derives
        let mut seen_facts = vec![false; self.facts.len()]; // unmetered: bounded by program facts
        let mut seen_fns = vec![false; self.functions.len()]; // unmetered: bounded by program functions
        loop {
            while let Some(read_idx) = read_queue.pop() {
                if !self.meter.charge(1) {
                    return;
                }
                if let Some(flag) = seen_reads.get_mut(read_idx)
                    && !*flag
                {
                    *flag = true;
                    if let Some(read) = comp.and_then(|c| c.reads.get(read_idx)) {
                        if let Some(ext) = self.externs.get(read.source.0) {
                            if let Some(needs) = &ext.needs {
                                core.merge(crate::capabilities::CoreNeeds::from_declared(needs));
                                self.resolve_call_domain_needs(
                                    needs,
                                    &ext.signature.parameters,
                                    &read.arguments,
                                    domain,
                                );
                            } else {
                                match ext.place {
                                    Side::Client | Side::Web => core.client = true,
                                    Side::Server => core.server = true,
                                }
                            }
                        }
                        for arg in self.meter.each(&read.arguments) {
                            expr_stack.push(&arg.value);
                        }
                        if let Some(when) = &read.when {
                            expr_stack.push(when);
                        }
                    }
                }
            }
            let Some(expr) = expr_stack.pop() else {
                break;
            };
            if !self.meter.charge(1) {
                return;
            }
            match &expr.kind {
                out::ExprKind::Read(out::Read::Resource(res_id)) => {
                    if !self.is_app_resource(res_id.0)
                        && let Some(res_info) = self.resources.get(res_id.0)
                    {
                        if let Some(needs) = &res_info.needs {
                            core.merge(crate::capabilities::CoreNeeds::from_declared(needs));
                            for id in self.meter.each(needs.static_domain_ids()) {
                                domain.insert(id);
                            }
                        } else {
                            match res_info.side {
                                Side::Client | Side::Web => core.client = true,
                                Side::Server => core.server = true,
                            }
                        }
                    }
                }
                out::ExprKind::Read(out::Read::Asked(read_idx))
                | out::ExprKind::Call(
                    out::Call::ReadPending(read_idx)
                    | out::Call::ReadFailed(read_idx)
                    | out::Call::ReadFailure(read_idx)
                    | out::Call::Current(read_idx),
                ) => {
                    read_queue.push(*read_idx);
                }
                out::ExprKind::Read(out::Read::Derive(derive_idx)) => {
                    if let Some(flag) = seen_derives.get_mut(*derive_idx)
                        && !*flag
                    {
                        *flag = true;
                        if let Some(Some(derive_expr)) = comp.and_then(|c| c.derive_values.get(*derive_idx)) {
                            expr_stack.push(derive_expr);
                        }
                    }
                }
                out::ExprKind::Read(out::Read::Fact(fact_id)) => {
                    if let Some(flag) = seen_facts.get_mut(fact_id.0)
                        && !*flag
                    {
                        *flag = true;
                        if let Some(Some(fact_expr)) = self.facts.get(fact_id.0).map(|f| &f.value) {
                            expr_stack.push(fact_expr);
                        }
                    }
                }
                out::ExprKind::Call(out::Call::Function { function, arguments }) => {
                    for arg in self.meter.each(arguments) {
                        expr_stack.push(&arg.value);
                    }
                    if let Some(flag) = seen_fns.get_mut(function.0)
                        && !*flag
                    {
                        *flag = true;
                        if let Some(Some(body)) = self.functions.get(function.0).map(|f| &f.body) {
                            expr_stack.push(body);
                        }
                    }
                }
                _ => {
                    expr.each_part(&mut |part| expr_stack.push(part));
                }
            }
        }
    }

    /// The rules that follow from a task or an `event server` running while
    /// the person is away (`task.here`, `event.away`, `event.reads_device`),
    /// and whether the program ever needs the server. What runs while she
    /// is away never reaches a mutation's `then` that needs her: an action
    /// that sends into one needs her itself ([`Checker::actions`]), so the
    /// task or the `on` line that runs it is refused here.
    fn away(&mut self, root: usize) {
        let Some(info) = self.components.get(root) else { return };
        let file = info.file;
        let meter = self.meter;
        let homes: Vec<Home> = meter.each(info.actions.iter()).map(|work| work.home).collect();
        let server_actions: Vec<bool> = meter.each(info.actions.iter()).map(|work| work.declared_server).collect();
        let lines: Vec<Vec<usize>> = meter.each(info.actions.iter()).map(|work| work.lines.clone()).collect();
        let binds: Vec<Vec<BindAt>> = meter.each(info.actions.iter()).map(|work| work.binds.clone()).collect();
        let reaches: Vec<bool> = meter.each(info.actions.iter()).map(|work| work.reaches_server).collect();
        let mut timed_ui_ambiguous = Vec::new();
        let mut change_contradicts_away = Vec::new();
        let mut within_non_client = Vec::new();
        let mut task_else_needs_client = Vec::new();
        let mut standalone_away = Vec::new();
        let mut standalone_server_hearings = Vec::new();
        for task in self.meter.each(info.tasks.iter()) {
            let away_only = self.only_while_away(&task.when);
            let action_needs_client = homes.get(task.action) == Some(&Home::Client);
            let action_needs_server = server_actions.get(task.action).copied().unwrap_or(false)
                || task.otherwise.is_some_and(|a| server_actions.get(a).copied().unwrap_or(false));
            let written_within = self
                .meter
                .each(info.task_syntax.iter())
                .find(|syn_task| syn_task.span == task.span)
                .and_then(|syn_task| syn_task.schedule.as_ref())
                .is_some_and(|schedule| schedule.within.is_some());
            if self.standalone
                && (away_only || task.needs_server || action_needs_server || task.starts == Some(Side::Server))
            {
                standalone_away.push((task.when.span, task.name.text.clone()));
            }
            if let Some(within) = task.within {
                if !action_needs_client {
                    within_non_client.push((within.span, task.name.text.clone()));
                }
                if let Some(else_act) = task.otherwise
                    && homes.get(else_act) == Some(&Home::Client)
                {
                    task_else_needs_client.push((within.span, else_act));
                }
                continue;
            }
            if written_within {
                // Invalid `within` already refused in `tasks()`; avoid cascading `task.here`.
                continue;
            }
            if away_only && task.only_here {
                change_contradicts_away.push((task.when.span, task.action));
                continue;
            }
            if matches!(task.schedule, Schedule::Change) {
                if away_only && action_needs_client {
                    change_contradicts_away.push((task.when.span, task.action));
                }
                continue;
            }
            if TaskDecl::runs_while_away(task.only_here, task.phone) && action_needs_client {
                timed_ui_ambiguous.push((task.when.span, task.action));
            }
        }
        // What an `event server` starts runs on the server, which hears it
        // whether or not she is in the app: it shows no component or reads
        // device state unless it declares a finite `within <dur>` window.
        let mut event_away = Vec::new();
        let mut event_within_non_client = Vec::new();
        let mut event_else_needs_client = Vec::new();
        for (hearing, _, written) in self.meter.each(&info.hearings) {
            if self.standalone && server_actions.get(hearing.action).copied().unwrap_or(false) {
                standalone_server_hearings.push((*written, hearing.event.text.clone(), hearing.action));
            }
            if hearing.side != Side::Server {
                continue;
            }
            let written_within = self
                .meter
                .each(info.hearing_syntax.iter())
                .find(|syn_h| syn_h.span == hearing.span)
                .is_some_and(|syn_h| syn_h.within.is_some());
            if let Some(within) = hearing.within {
                if homes.get(hearing.action) != Some(&Home::Client) {
                    event_within_non_client.push((within.span, hearing.event.text.clone(), hearing.action));
                }
                if let Some(else_act) = hearing.otherwise
                    && homes.get(else_act) == Some(&Home::Client)
                {
                    event_else_needs_client.push((within.span, hearing.event.text.clone(), else_act));
                }
                continue;
            }
            if written_within {
                // Invalid `within` already refused in `hearings()`; avoid cascading `event.away`.
                continue;
            }
            if homes.get(hearing.action) == Some(&Home::Client) {
                event_away.push((*written, hearing.event.text.clone(), hearing.action));
            }
        }
        // What a task or hearing (or its `else`) can run, through lines and
        // the `then` of each mutation sent into.
        let mut seeds: Vec<usize> = self.meter.each(&info.tasks).map(|task| task.action).collect();
        for task in self.meter.each(&info.tasks) {
            if let Some(else_act) = task.otherwise {
                seeds.push(else_act);
            }
        }
        for (hearing, _, _) in self.meter.each(&info.hearings) {
            seeds.push(hearing.action);
            if let Some(else_act) = hearing.otherwise {
                seeds.push(else_act);
            }
        }
        let mut reached = vec![false; homes.len()]; // unmetered: one mark for each action, charged as `homes` was built
        while let Some(action) = seeds.pop() {
            if !meter.charge(1) {
                break;
            }
            match reached.get_mut(action) {
                Some(seen) if !*seen => *seen = true,
                _ => continue,
            }
            if reaches.get(action).copied().unwrap_or(false) {
                self.needs_server = true;
            }
            seeds.extend(meter.each(lines.get(action).into_iter().flatten().copied()));
            seeds.extend(meter.each(binds.get(action).into_iter().flatten().map(|bind| bind.action)));
        }
        // A line of the root the reader refused may be what keeps a run
        // from coming due while the person is away.
        if self.incomplete_component(root) {
            return;
        }
        // unmetered: at most one for each `on` line, charged as they were read
        for (at, event, action) in event_away {
            // What it runs shows no component and reads what only her device
            // knows: refused at the read (`event.reads_device`).
            if let Some(read) = self.quiet_phone_read(root, action) {
                let name = self.phone_fact_name(read.fact).to_string();
                let message = format!(
                    "the server runs this when `{event}` arrives, and is never told `{name}`, which only her device knows: add `needs ui  {} 3d` on `{} {event}`, or set state and read `{name}` in a `change(...)` task",
                    words::WITHIN,
                    words::ON
                );
                let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
                let note = actions.get(action).map(|action| format!("`{}` is run on the server when `{event}` arrives", action.name.text));
                let mut found = Raised::new(file, read.at, ids::EVENT_READS_DEVICE, message, ids::EVENT_READS_DEVICE.remedy());
                if let Some(note) = note {
                    found.also.push(Seen { file, at, note });
                }
                self.raise(found);
                continue;
            }
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let message = format!(
                "`{event}` is an `{} {}`, which can arrive while she is away, and what `{} {event}` runs needs `ui` or `client` without a `{} <duration>` window",
                words::EVENT,
                words::SERVER,
                words::ON,
                words::WITHIN
            );
            let mut found = Raised::new(file, at, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` needs `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each `on` line
        for (at, event, action) in event_within_non_client {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let act_name = actions.get(action).map_or("this action", |a| a.name.text.as_str());
            let message = format!(
                "`{}` on `{} {event}` is only for actions that need `ui` or `client` (`{act_name}` can already run on the server while away): add `needs ui` on `action {act_name}` to hold delivery, or remove `{}`",
                words::WITHIN,
                words::ON,
                words::WITHIN
            );
            let mut found = Raised::new(file, at, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` does not need `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each `on` line
        for (at, event, action) in standalone_server_hearings {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let act_name = actions.get(action).map_or("this action", |a| a.name.text.as_str());
            let message = format!(
                "`{} {event}` runs `{act_name}`, which requires `server` and is not available in standalone mode",
                words::ON
            );
            self.refuse(file, at, ids::STANDALONE_SERVER_DECLARATION, message, ids::STANDALONE_SERVER_DECLARATION.remedy());
        }
        // unmetered: at most one for each `on` line
        for (at, event, action) in event_else_needs_client {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let message = format!(
                "the `{}` fallback for `{} {event}` runs on the server when `{}` expires while she is away, so it cannot need `ui` or `client`",
                words::ELSE,
                words::ON,
                words::WITHIN
            );
            let mut found = Raised::new(file, at, ids::EVENT_AWAY, message, ids::EVENT_AWAY.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` needs `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each task, charged as the tasks were read
        for (at, action) in timed_ui_ambiguous {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let message = "this timed task runs an action that needs `ui` or `client`: add `needs ui` on the task (foreground timer) or `within <duration>` on its schedule (wall-clock timer with owed delivery)".to_string();
            let mut found = Raised::new(file, at, ids::TASK_HERE, message, ids::TASK_HERE.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` needs `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each task
        for (at, action) in change_contradicts_away {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let message = "this task's `when` requires `not app.open`, so its action cannot need `ui` or `client`".to_string();
            let mut found = Raised::new(file, at, ids::TASK_HERE, message, ids::TASK_HERE.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` needs `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each task
        for (at, task_name) in within_non_client {
            let message = format!(
                "`{}` on task `{task_name}` is only for actions that need `ui` or `client` (this action can already run while away)",
                words::WITHIN
            );
            self.refuse(file, at, ids::TASK_LENGTH, message, ids::TASK_LENGTH.remedy());
        }
        // unmetered: at most one for each task
        for (at, action) in task_else_needs_client {
            let actions = self.components.get(root).map(|info| info.action_syntax.as_slice()).unwrap_or_default();
            let message = format!(
                "a task's `{}` fallback runs when `{}` expires while the person is away, so it cannot need `ui` or `client`",
                words::ELSE,
                words::WITHIN
            );
            let mut found = Raised::new(file, at, ids::TASK_HERE, message, ids::TASK_HERE.remedy());
            if let Some(name) = actions.get(action).map(|action| &action.name) {
                found.also.push(Seen { file, at: name.span, note: format!("`{}` needs `ui` or `client`", name.text) });
            }
            self.raise(found);
        }
        // unmetered: at most one for each task, charged as the tasks were read
        for (at, task_name) in standalone_away {
            let message = format!(
                "task `{task_name}` requires a remote server scheduler (`not app.open` or `needs server`), which is not available in standalone mode"
            );
            self.refuse(file, at, ids::STANDALONE_SERVER_ONLY_TASK, message, ids::STANDALONE_SERVER_ONLY_TASK.remedy());
        }
    }

    /// Returns whether `expr` reads `env(platform)` or `device.platform`.
    fn is_platform_expr(&self, expr: &out::Expr) -> bool {
        let mut cur = expr;
        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &cur.kind {
            if !self.meter.charge(1) {
                return false;
            }
            cur = inner;
        }
        match &cur.kind {
            out::ExprKind::Call(out::Call::Env(primer_plan::EnvField::Platform)) => true,
            out::ExprKind::Field {
                of,
                field: out::Field::Shape { shape, index },
            } => {
                let field_is_platform = self
                    .shapes
                    .get(shape.0)
                    .and_then(|decl| decl.fields.get(*index))
                    .is_some_and(|field| field.name.text == crate::library::DEVICE_PLATFORM);
                if !field_is_platform {
                    return false;
                }
                let mut base = of.as_ref();
                while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &base.kind {
                    if !self.meter.charge(1) {
                        return false;
                    }
                    base = inner;
                }
                match &base.kind {
                    out::ExprKind::Read(out::Read::Resource(res_id)) => self
                        .resources
                        .get(res_id.0)
                        .is_some_and(|res| {
                            res.syntax.name.text == crate::library::CONNECTION.1
                                && self
                                    .files
                                    .get(res.file)
                                    .is_some_and(|file| file.shipped && file.path == crate::library::CONNECTION.0)
                        }),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn literal_text_expr<'e>(&'e self, expr: &'e out::Expr) -> Option<&'e str> {
        let mut cur = expr;
        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &cur.kind {
            if !self.meter.charge(1) {
                return None;
            }
            cur = inner;
        }
        match &cur.kind {
            out::ExprKind::Text(text) => Some(text.as_str()),
            out::ExprKind::Read(out::Read::Value { of, value }) => self.member_at(*of, *value).map(String::as_str),
            _ => None,
        }
    }

    fn expr_platform_check<'e>(&'e self, expr: &'e out::Expr) -> Option<(bool, &'e str)> {
        let mut cur = expr;
        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &cur.kind {
            if !self.meter.charge(1) {
                return None;
            }
            cur = inner;
        }
        let out::ExprKind::Binary { operator, left, right } = &cur.kind else {
            return None;
        };
        let equal = match operator {
            syn::Operator::Equal => true,
            syn::Operator::NotEqual => false,
            _ => return None,
        };
        if self.is_platform_expr(left)
            && let Some(text) = self.literal_text_expr(right)
        {
            return Some((equal, text));
        }
        if self.is_platform_expr(right)
            && let Some(text) = self.literal_text_expr(left)
        {
            return Some((equal, text));
        }
        None
    }

    /// Returns `true` when `cond` statically cannot hold on hosted web (such as
    /// `device.platform == "ios"`, `env(platform) != "web"`, or a positive check
    /// naming a `surface="default"` route entry).
    fn expr_excludes_web(&self, root: usize, cond: &out::Expr, negated: bool, depth: u8) -> bool {
        if !self.meter.charge(1) || depth > 16 {
            return false;
        }
        let mut expr = cond;
        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &expr.kind {
            if !self.meter.charge(1) {
                return false;
            }
            expr = inner;
        }
        match &expr.kind {
            out::ExprKind::Not(inner) => self.expr_excludes_web(root, inner, !negated, depth.saturating_add(1)),
            out::ExprKind::Binary {
                operator: syn::Operator::And,
                left,
                right,
            } => {
                if !negated {
                    self.expr_excludes_web(root, left, false, depth.saturating_add(1))
                        || self.expr_excludes_web(root, right, false, depth.saturating_add(1))
                } else {
                    self.expr_excludes_web(root, left, true, depth.saturating_add(1))
                        && self.expr_excludes_web(root, right, true, depth.saturating_add(1))
                }
            }
            out::ExprKind::Binary {
                operator: syn::Operator::Or,
                left,
                right,
            } => {
                if !negated {
                    self.expr_excludes_web(root, left, false, depth.saturating_add(1))
                        && self.expr_excludes_web(root, right, false, depth.saturating_add(1))
                } else {
                    self.expr_excludes_web(root, left, true, depth.saturating_add(1))
                        || self.expr_excludes_web(root, right, true, depth.saturating_add(1))
                }
            }
            out::ExprKind::Read(out::Read::Derive(idx)) => self
                .components
                .get(root)
                .and_then(|info| info.derive_values.get(*idx))
                .and_then(Option::as_ref)
                .is_some_and(|val| self.expr_excludes_web(root, val, negated, depth.saturating_add(1))),
            out::ExprKind::Read(out::Read::Fact(fact_id)) => self
                .facts
                .get(fact_id.0)
                .and_then(|fact| fact.value.as_ref())
                .is_some_and(|val| self.expr_excludes_web(root, val, negated, depth.saturating_add(1))),
            _ => {
                if let Some((equal, value)) = self.expr_platform_check(expr) {
                    let effective_equal = equal ^ negated;
                    return if effective_equal { value != "web" } else { value == "web" };
                }
                if !negated
                    && let out::ExprKind::Binary {
                        operator: syn::Operator::Equal,
                        left,
                        right,
                    } = &expr.kind
                    && let Some(table) = self.table.as_ref()
                {
                    let is_entry_name = |e: &out::Expr| {
                        let mut cur = e;
                        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &cur.kind {
                            if !self.meter.charge(1) {
                                return false;
                            }
                            cur = inner;
                        }
                        matches!(
                            &cur.kind,
                            out::ExprKind::Field {
                                field: out::Field::Entry(out::EntryField::Name),
                                ..
                            }
                        )
                    };
                    let named = if is_entry_name(left) {
                        self.literal_text_expr(right)
                    } else if is_entry_name(right) {
                        self.literal_text_expr(left)
                    } else {
                        None
                    };
                    if let Some(name) = named {
                        for route in self.meter.each(&table.routes) {
                            if route.row.name.text == name {
                                return route.row.surface != syn::RouteSurface::Web;
                            }
                        }
                    }
                }
                false
            }
        }
    }

    /// Returns `true` when `cond` statically requires hosted web (so its `else`
    /// branch cannot run on hosted web).
    fn expr_requires_web(&self, root: usize, cond: &out::Expr, negated: bool, depth: u8) -> bool {
        if !self.meter.charge(1) || depth > 16 {
            return false;
        }
        let mut expr = cond;
        while let out::ExprKind::As(inner) | out::ExprKind::Unwrap(inner) = &expr.kind {
            if !self.meter.charge(1) {
                return false;
            }
            expr = inner;
        }
        match &expr.kind {
            out::ExprKind::Not(inner) => self.expr_requires_web(root, inner, !negated, depth.saturating_add(1)),
            out::ExprKind::Binary {
                operator: syn::Operator::And,
                left,
                right,
            } if !negated => {
                self.expr_requires_web(root, left, false, depth.saturating_add(1))
                    || self.expr_requires_web(root, right, false, depth.saturating_add(1))
            }
            out::ExprKind::Binary {
                operator: syn::Operator::Or,
                left,
                right,
            } if !negated => {
                self.expr_requires_web(root, left, false, depth.saturating_add(1))
                    && self.expr_requires_web(root, right, false, depth.saturating_add(1))
            }
            out::ExprKind::Read(out::Read::Derive(idx)) => self
                .components
                .get(root)
                .and_then(|info| info.derive_values.get(*idx))
                .and_then(Option::as_ref)
                .is_some_and(|val| self.expr_requires_web(root, val, negated, depth.saturating_add(1))),
            out::ExprKind::Read(out::Read::Fact(fact_id)) => self
                .facts
                .get(fact_id.0)
                .and_then(|fact| fact.value.as_ref())
                .is_some_and(|val| self.expr_requires_web(root, val, negated, depth.saturating_add(1))),
            _ => {
                if let Some((equal, value)) = self.expr_platform_check(expr) {
                    let effective_equal = equal ^ negated;
                    return effective_equal && value == "web";
                }
                false
            }
        }
    }

    /// Evaluates the set of default-surface routes flowing out of `seed`,
    /// following locals, parameters, state slots, derives, and nested helper
    /// function calls while skipping statically non-web branches.
    #[allow(clippy::too_many_arguments)]
    fn eval_non_web_routes(
        &self,
        root: usize,
        file: usize,
        info: &super::ComponentInfo<'_>,
        table: &super::router::Table<'_>,
        seed: &out::Expr,
        cur_file: usize,
        fallback_span: Span,
        in_scope: bool,
        locals: &std::collections::BTreeMap<usize, std::collections::BTreeMap<usize, (usize, Span)>>,
        params: &[std::collections::BTreeMap<usize, (usize, Span)>],
        state_routes: &std::collections::BTreeMap<usize, std::collections::BTreeMap<usize, (usize, Span)>>,
        fn_params: Option<&[std::collections::BTreeMap<usize, (usize, Span)>]>,
        active_fns: &mut [bool],
        depth: u8,
    ) -> std::collections::BTreeMap<usize, (usize, Span)> {
        type RouteMap = std::collections::BTreeMap<usize, (usize, Span)>;
        let mut out = RouteMap::new();
        if !self.meter.charge(1) || depth > 32 {
            return out;
        }
        let meter = self.meter;
        let merge = |dst: &mut RouteMap, src: &RouteMap| {
            for (&route_idx, &loc) in meter.each(src) {
                dst.entry(route_idx).or_insert(loc);
            }
        };
        let mut seen_derives: Vec<bool> = vec![false; info.derive_values.len()]; // unmetered: one mark per root derive
        let mut seen_states: Vec<bool> = vec![false; info.state_values.len()]; // unmetered: one mark per root state
        let mut stack: Vec<(&out::Expr, usize, bool)> = vec![(seed, cur_file, in_scope)];
        while let Some((expr, expr_file, scope)) = stack.pop() {
            if !meter.charge(1) {
                break;
            }
            match &expr.kind {
                out::ExprKind::Call(out::Call::Router(out::RouterCall::Path { route, .. })) => {
                    if let Some(target) = table.routes.get(*route)
                        && target.row.surface != syn::RouteSurface::Web
                    {
                        let loc = if expr_file == file {
                            (file, expr.span)
                        } else {
                            (file, fallback_span)
                        };
                        out.entry(*route).or_insert(loc);
                    }
                }
                out::ExprKind::Call(out::Call::Router(out::RouterCall::Change { router, place, .. })) => {
                    if let Some(place) = place {
                        stack.push((place, expr_file, scope));
                    }
                    stack.push((router, expr_file, scope));
                }
                out::ExprKind::Call(out::Call::Router(
                    out::RouterCall::New
                    | out::RouterCall::Top { .. }
                    | out::RouterCall::Depth { .. }
                    | out::RouterCall::Query { .. },
                )) => {}
                out::ExprKind::If { condition, then, otherwise } => {
                    if !self.expr_requires_web(root, condition, false, 0) {
                        stack.push((otherwise, expr_file, scope));
                    }
                    if !self.expr_excludes_web(root, condition, false, 0) {
                        stack.push((then, expr_file, scope));
                    }
                }
                out::ExprKind::Read(out::Read::Let(local)) if scope => {
                    if let Some(bound) = locals.get(local) {
                        merge(&mut out, bound);
                    }
                }
                out::ExprKind::Read(out::Read::Parameter(idx)) => {
                    if let Some(fparams) = fn_params {
                        if let Some(bound) = fparams.get(*idx) {
                            merge(&mut out, bound);
                        }
                    } else if scope
                        && let Some(bound) = params.get(*idx)
                    {
                        merge(&mut out, bound);
                    }
                }
                out::ExprKind::Read(out::Read::Derive(derive_idx)) => {
                    if let Some(flag) = seen_derives.get_mut(*derive_idx)
                        && !*flag
                    {
                        *flag = true;
                        if let Some(Some(derive_expr)) = info.derive_values.get(*derive_idx) {
                            stack.push((derive_expr, file, false));
                        }
                    }
                }
                out::ExprKind::Read(out::Read::State(state_idx)) => {
                    if !self.is_router_state(root, *state_idx)
                        && let Some(flag) = seen_states.get_mut(*state_idx)
                        && !*flag
                    {
                        *flag = true;
                        if let Some(Some(init)) = info.state_values.get(*state_idx) {
                            stack.push((init, file, false));
                        }
                        if let Some(written) = state_routes.get(state_idx) {
                            merge(&mut out, written);
                        }
                    }
                }
                out::ExprKind::Call(out::Call::Function { function, arguments }) => {
                    if active_fns.get(function.0).copied().unwrap_or(true) {
                        continue;
                    }
                    if let Some(func) = self.functions.get(function.0) {
                        let mut evaluated_args: Vec<RouteMap> =
                            vec![RouteMap::new(); func.signature.parameters.len()]; // unmetered: fixed parameter list
                        for arg in meter.each(arguments) {
                            let out::To::Parameter(pos) = arg.to;
                            let arg_routes = self.eval_non_web_routes(
                                root,
                                file,
                                info,
                                table,
                                &arg.value,
                                expr_file,
                                fallback_span,
                                scope,
                                locals,
                                params,
                                state_routes,
                                fn_params,
                                active_fns,
                                depth.saturating_add(1),
                            );
                            if let Some(slot) = evaluated_args.get_mut(pos) {
                                merge(slot, &arg_routes);
                            }
                        }
                        if let Some(body) = func.body.as_ref() {
                            if let Some(flag) = active_fns.get_mut(function.0) {
                                *flag = true;
                            }
                            let body_routes = self.eval_non_web_routes(
                                root,
                                file,
                                info,
                                table,
                                body,
                                func.file,
                                fallback_span,
                                false,
                                locals,
                                params,
                                state_routes,
                                Some(&evaluated_args),
                                active_fns,
                                depth.saturating_add(1),
                            );
                            if let Some(flag) = active_fns.get_mut(function.0) {
                                *flag = false;
                            }
                            merge(&mut out, &body_routes);
                        }
                    }
                }
                _ => {
                    expr.each_part(&mut |part| {
                        stack.push((part, expr_file, scope));
                    });
                }
            }
        }
        out
    }

    /// Actions directly invoked by an `event web` hearing (including any root
    /// action they synchronously call or immediate `change(...)` task they
    /// trigger) may only initially push, replace, go, or open routes marked
    /// `surface="web"` (`event.web.route_surface`).
    fn web_entry_routes(&mut self, root: usize) {
        if self.incomplete_component(root) {
            return;
        }
        let Some(table) = self.table.as_ref() else { return };
        let Some(info) = self.components.get(root) else { return };
        let file = info.file;
        let meter = self.meter;
        let web_hearings: Vec<(usize, String, Span)> = meter
            .each(&info.hearings)
            .filter(|(hearing, ..)| hearing.side == Side::Web)
            .map(|(hearing, _, written)| (hearing.action, hearing.event.text.clone(), *written))
            .collect();
        if web_hearings.is_empty() {
            return;
        }

        // Abstract domain: map of non-web route index -> first `(file, span)`
        // where it enters the expression. Monotone and bounded by
        // `table.routes.len()`, so fixed-point propagation over action calls,
        // helper functions, derives, states, and immediate tasks converges
        // cleanly without arbitrary call-count or depth truncation.
        type RouteMap = std::collections::BTreeMap<usize, (usize, Span)>;

        let merge_routes = |dst: &mut RouteMap, src: &RouteMap| -> bool {
            let mut grew = false;
            for (&route_idx, &loc) in meter.each(src) {
                if let std::collections::btree_map::Entry::Vacant(slot) = dst.entry(route_idx) {
                    slot.insert(loc);
                    grew = true;
                }
            }
            grew
        };

        // Helper: returns root state indices read by `cond` (including the
        // router state, following root derives) so we know which immediate
        // `change(...)` tasks are armed by the `event web` entry step.
        let cond_read_states = |cond: &out::Expr| -> std::collections::BTreeSet<usize> {
            let mut states = std::collections::BTreeSet::new();
            let mut seen_derives = vec![false; info.derive_values.len()]; // unmetered: one mark per root derive
            let mut stack: Vec<&out::Expr> = vec![cond];
            while let Some(expr) = stack.pop() {
                if !meter.charge(1) {
                    break;
                }
                match &expr.kind {
                    out::ExprKind::Read(out::Read::State(state_idx)) => {
                        states.insert(*state_idx);
                    }
                    out::ExprKind::Read(out::Read::Derive(d_idx)) => {
                        if let Some(flag) = seen_derives.get_mut(*d_idx)
                            && !*flag
                        {
                            *flag = true;
                            if let Some(Some(d_expr)) = info.derive_values.get(*d_idx) {
                                stack.push(d_expr);
                            }
                        }
                    }
                    _ => expr.each_part(&mut |part| stack.push(part)),
                }
            }
            states
        };

        let mut refused: Vec<(usize, Span, String, String, Span)> = Vec::new();
        let mut reported: std::collections::BTreeSet<(usize, u32, u32, String)> = std::collections::BTreeSet::new();

        for (start_action, event_name, heard_at) in meter.each(&web_hearings) {
            let mut action_visited = vec![false; info.actions.len()]; // unmetered: one flag per root action
            let mut action_params: Vec<Vec<RouteMap>> = meter
                .each(&info.receives)
                .map(|params| {
                    meter.charge(params.len());
                    vec![RouteMap::new(); params.len()] // unmetered: charged above
                })
                .collect();
            let mut state_routes: std::collections::BTreeMap<usize, RouteMap> = std::collections::BTreeMap::new();
            let mut written_state_ids: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
            let mut queued_tasks = vec![false; info.tasks.len()]; // unmetered: one flag per root task
            let mut active_fns = vec![false; self.functions.len()]; // unmetered: one mark per function
            let mut worklist: Vec<usize> = vec![*start_action];

            while let Some(action_idx) = worklist.pop() {
                if !meter.charge(1) {
                    break;
                }
                if let Some(flag) = action_visited.get_mut(action_idx) {
                    *flag = true;
                }
                let Some(work) = info.actions.get(action_idx) else { continue };
                let params = action_params.get(action_idx).cloned().unwrap_or_default();
                let mut locals: std::collections::BTreeMap<usize, RouteMap> = std::collections::BTreeMap::new();
                let mut step_stack: Vec<&Step> = work.steps.iter().rev().collect(); // unmetered: charged as popped
                while let Some(step) = step_stack.pop() {
                    if !meter.charge(1) {
                        break;
                    }
                    match step {
                        Step::Let { span, local, value, .. } => {
                            let routes = self.eval_non_web_routes(
                                root,
                                file,
                                info,
                                table,
                                value,
                                file,
                                *span,
                                true,
                                &locals,
                                &params,
                                &state_routes,
                                None,
                                &mut active_fns,
                                0,
                            );
                            let entry = locals.entry(*local).or_default();
                            let _ = merge_routes(entry, &routes);
                        }
                        Step::Assign { span, state, value } => {
                            let routes = self.eval_non_web_routes(
                                root,
                                file,
                                info,
                                table,
                                value,
                                file,
                                *span,
                                true,
                                &locals,
                                &params,
                                &state_routes,
                                None,
                                &mut active_fns,
                                0,
                            );
                            written_state_ids.insert(*state);
                            if self.is_router_state(root, *state) {
                                for (&route_idx, &(err_file, err_span)) in meter.each(&routes) {
                                    if let Some(target) = table.routes.get(route_idx) {
                                        let key = (
                                            err_file,
                                            err_span.start.line,
                                            err_span.start.column,
                                            target.row.name.text.clone(),
                                        );
                                        if reported.insert(key) {
                                            refused.push((
                                                err_file,
                                                err_span,
                                                target.row.name.text.clone(),
                                                event_name.clone(),
                                                *heard_at,
                                            ));
                                        }
                                    }
                                }
                            } else {
                                let entry = state_routes.entry(*state).or_default();
                                let _ = merge_routes(entry, &routes);
                            }
                        }
                        Step::If { condition, then, otherwise, .. } => {
                            if let Some(otherwise) = otherwise
                                && !self.expr_requires_web(root, condition, false, 0)
                            {
                                step_stack.extend(otherwise.iter().rev()); // unmetered: charged as popped
                            }
                            if !self.expr_excludes_web(root, condition, false, 0) {
                                step_stack.extend(then.iter().rev()); // unmetered: charged as popped
                            }
                        }
                        Step::Match { cases, .. } => {
                            for case in cases.iter().rev() { // unmetered: charged as popped
                                step_stack.extend(case.steps.iter().rev()); // unmetered: charged as popped
                            }
                        }
                        Step::Action { span, action: callee, arguments } => {
                            meter.charge(arguments.len());
                            let mut arg_maps: Vec<RouteMap> = Vec::with_capacity(arguments.len()); // unmetered: charged above
                            for arg in meter.each(arguments) {
                                arg_maps.push(self.eval_non_web_routes(
                                    root,
                                    file,
                                    info,
                                    table,
                                    arg,
                                    file,
                                    *span,
                                    true,
                                    &locals,
                                    &params,
                                    &state_routes,
                                    None,
                                    &mut active_fns,
                                    0,
                                ));
                            }
                            let mut grew = false;
                            if let Some(dst_params) = action_params.get_mut(*callee) {
                                for (idx, map) in meter.each(&arg_maps).enumerate() {
                                    if let Some(dst) = dst_params.get_mut(idx) {
                                        grew |= merge_routes(dst, map);
                                    }
                                }
                            }
                            if !action_visited.get(*callee).copied().unwrap_or(true) || grew {
                                worklist.push(*callee);
                            }
                        }
                        Step::SendInto { .. }
                        | Step::Send { .. }
                        | Step::Prop { .. }
                        | Step::Request { .. }
                        | Step::Clear { .. }
                        | Step::Refresh { .. }
                        | Step::Fire { .. }
                        | Step::Haptic { .. } => {}
                    }
                }

                // Queue any immediate `change(...)` root task that is eligible
                // on hosted web and either reads a state (including the router)
                // written during the web entry step or reads no state at all
                // (e.g. `when here`).
                for (t_idx, task) in meter.each(&info.tasks).enumerate() {
                    if queued_tasks.get(t_idx).copied().unwrap_or(true)
                        || !matches!(task.schedule, out::Schedule::Change)
                        || self.expr_excludes_web(root, &task.when, false, 0)
                    {
                        continue;
                    }
                    let reads = cond_read_states(&task.when);
                    if reads.is_empty() || meter.each(&reads).any(|s| written_state_ids.contains(s)) {
                        if let Some(flag) = queued_tasks.get_mut(t_idx) {
                            *flag = true;
                        }
                        if !action_visited.get(task.action).copied().unwrap_or(true) {
                            worklist.push(task.action);
                        }
                    }
                }
            }
        }
        // unmetered: one per invalid initial route push found above
        for (err_file, at, route_name, event_name, heard_at) in refused {
            let message = format!(
                "`{route_name}` is a default-surface route, and `{event_name}` runs on hosted web: its initial route must be marked `{}=\"{}\"`",
                words::SURFACE,
                words::WEB
            );
            let mut raised = Raised::new(err_file, at, ids::EVENT_WEB_ROUTE_SURFACE, message, ids::EVENT_WEB_ROUTE_SURFACE.remedy());
            raised.also.push(Seen {
                file,
                at: heard_at,
                note: format!("`{} {event_name}` is the hosted web entry event here", words::ON),
            });
            self.raise(raised);
        }
    }
}

/// A remedy from a clause a place writes into its message as well: the
/// clause as a sentence.
/// A place that runs something, for what it offers in place of what is
/// not an action ([`Checker::offered`]).
/// The value type a `change=` handler receives as its last argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChangeKind {
    /// `input` or `select`: `string`.
    Text,
    /// `toggle`: `boolean`.
    Bool,
    /// `slider`: `number`.
    Number,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Offer {
    /// What a task's schedule names (`true` for the root, `false` for a recording).
    Task(bool),
    /// An action prop filled on a route's row.
    Fill,
    /// `press=` in a view, of this component.
    Press(usize),
    /// `change=` in a view, of this component, which runs what it names
    /// with the control's new value last ([`Checker::change_verdict`]).
    Change(usize, ChangeKind),
    /// `timeupdate=` or `durationchange=` on a `video` in a view, which runs
    /// what it names with seconds (`number`) last ([`Checker::video_seconds_verdict`]).
    VideoSeconds(usize, &'static str),
    /// A typed `Event<T>` attribute on a `scene3d` in a view, which runs what
    /// it names with the event's payload value last ([`Checker::scene3d_event_verdict`]).
    Scene3dEvent(usize, ChangeKind),
    /// An action prop filled where a component is used in the view of
    /// this component.
    Use(usize),
}

impl Offer {
    /// Whether the place takes a request, in the root: only a row's prop,
    /// which the presented screen runs later. The one rule of it, which
    /// [`request_refused`] says and the place's near names follow.
    pub(super) fn requests(self) -> bool {
        matches!(self, Offer::Fill)
    }
}

/// What a place that runs something, as `offer` says, gives the request
/// `name` written at `at`: `None` where it takes one ([`Offer::requests`]);
/// at a task's schedule `task.action`; and where a use hands a prop on, or
/// a tap runs something, a request is the root's to make
/// (`flow.outside_root`): a use hands down an action that makes it.
fn request_refused(offer: Offer, at: Span, name: &str) -> Option<Said> {
    match offer {
        _ if offer.requests() => None,
        Offer::Task(is_root) => Some(Said {
            at,
            kind: ids::TASK_ACTION,
            message: format!(
                "`{name}` is a request, and a schedule names an action of {} that takes nothing",
                if is_root { "the root" } else { "this component" }
            ),
            fix: ids::TASK_ACTION.remedy(),
        }),
        Offer::Fill
        | Offer::Press(_)
        | Offer::Change(_, _)
        | Offer::VideoSeconds(_, _)
        | Offer::Scene3dEvent(_, _)
        | Offer::Use(_) => Some(outside_root_said(at, name)),
    }
}

/// Who fills a component's props ([`Checker::fill_props`]), and where its
/// name is written, for a prop left out.
#[derive(Debug, Clone, Copy)]
pub(super) enum Filler {
    /// A row of the root's routes, named at `name`.
    Row { name: Span },
    /// A use in the view of `parent`, its component's name written at
    /// `name`.
    Use { parent: usize, name: Span },
    /// A use inside a `preview` block, its component's name written at
    /// `name`.
    Preview { name: Span },
}

/// What a fill hands an action prop: an action of the component it is
/// written in, or one of its action props, with the values that prop
/// takes.
enum Handed {
    Action(usize),
    Prop(usize, Vec<Ty>),
}

/// What the waiting conditions of one root's tasks have settled of what
/// each derive, fact and function body reads, kept for all of them: facts
/// read as they are, the calls whose answers are read, and the clock.
#[derive(Default)]
pub(super) struct Walks {
    bare: Prepared<Bare>,
    calls: Prepared<Calls>,
    clock: Prepared<Clock>,
}

/// The calls a value reads the answers of ([`Checker::open_calls`]), at
/// most [`MAX_CALLS`]: each added and each copied is charged first, and
/// one past the cap spends the checker's work, so the program is refused
/// as `limit.work` and nothing more is kept. Every one is wanted, so none
/// settles what reads it at once.
#[derive(Debug, Clone, Default)]
pub(super) struct Calls(BTreeSet<Open>);

impl Calls {
    /// Adds `open`, charging a unit.
    fn add(&mut self, open: Open, max_calls: usize, meter: &Meter) {
        if meter.charge(1) {
            self.keep(open, max_calls, meter);
        }
    }

    /// Adds each of `other`'s, charging its size first.
    fn join(&mut self, other: &Calls, max_calls: usize, meter: &Meter) {
        if !meter.charge(other.0.len()) {
            return;
        }
        for open in other.0.iter() { // unmetered: charged above, one unit for each
            self.keep(*open, max_calls, meter);
        }
    }

    /// Keeps `open`, or spends the checker's work if that would pass
    /// `max_calls`.
    fn keep(&mut self, open: Open, max_calls: usize, meter: &Meter) {
        if self.0.contains(&open) || meter.out() {
            return;
        }
        if self.0.len() >= max_calls {
            // More calls than a plan holds: every charge from here fails,
            // and the program is refused as `limit.work`.
            meter.charge(usize::MAX);
            return;
        }
        self.0.insert(open);
    }

    /// Whether it holds no call.
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Settles for Calls {
    const LOOPING: Self = Calls(BTreeSet::new());
    const BODILESS: Self = Calls(BTreeSet::new());
    const NOTHING: Self = Calls(BTreeSet::new());
    fn found(&self) -> bool {
        false
    }
}

/// A call a part reads the answer of ([`Checker::open_calls`]): a
/// mutation or a resource the root asks, by position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Open {
    Mutation(usize),
    Read(usize),
}

/// `a call in open is out ? helps : part`: a send into one of the
/// mutations out or waiting its turn (`pending`), or an ask of one of the
/// resources out or owed. While one is, the part has no answer yet, and is
/// given the one that helps; once each is in, the part as written.
fn open_while(part: &out::Expr, open: &Calls, helps: bool, meter: &Meter) -> out::Expr {
    let span = part.span;
    let out: Vec<out::Expr> = meter
        .each(open.0.iter())
        .map(|open| out::Expr {
            span,
            ty: Ty::Boolean,
            kind: out::ExprKind::Call(match *open {
                Open::Mutation(index) => out::Call::Pending(index),
                Open::Read(index) => out::Call::ReadPending(index),
            }),
        })
        .collect();
    match any_of(span, out, meter) {
        Some(guard) => out::Expr {
            span,
            ty: Ty::Boolean,
            kind: out::ExprKind::If { condition: Box::new(guard), then: Box::new(written_out(span, helps)), otherwise: Box::new(part.clone()) },
        },
        None => part.clone(),
    }
}

/// `parts` joined by `or` as a balanced tree, its depth one more than log2
/// of their count, at most [`MAX_CALLS`]: the only place an `or` of many
/// is built. Charges a unit for each part at each level.
fn any_of(span: Span, mut parts: Vec<out::Expr>, meter: &Meter) -> Option<out::Expr> {
    if parts.len() <= 1 || !meter.charge(parts.len()) {
        return parts.pop();
    }
    let right = parts.split_off(parts.len() / 2);
    match (any_of(span, parts, meter), any_of(span, right, meter)) {
        (Some(left), Some(right)) => Some(both(span, false, left, right)),
        (left, right) => left.or(right),
    }
}

/// `true` or `false` written out at `span`.
fn written_out(span: Span, value: bool) -> out::Expr {
    out::Expr { span, ty: Ty::Boolean, kind: out::ExprKind::Boolean(value) }
}

/// `not inner`, worked out when `inner` is written out.
fn not(span: Span, inner: out::Expr) -> out::Expr {
    match inner.kind {
        out::ExprKind::Boolean(value) => written_out(span, !value),
        _ => out::Expr { span, ty: Ty::Boolean, kind: out::ExprKind::Not(Box::new(inner)) },
    }
}

/// `left and right` when `and` is true, else `left or right`, worked out
/// when a side is written out: the side that settles it, or the other.
fn both(span: Span, and: bool, left: out::Expr, right: out::Expr) -> out::Expr {
    match (&left.kind, &right.kind) {
        (out::ExprKind::Boolean(value), _) | (_, out::ExprKind::Boolean(value)) if *value != and => written_out(span, !and),
        (out::ExprKind::Boolean(_), _) => right,
        (_, out::ExprKind::Boolean(_)) => left,
        _ => {
            let operator = if and { syn::Operator::And } else { syn::Operator::Or };
            out::Expr { span, ty: Ty::Boolean, kind: out::ExprKind::Binary { operator, left: Box::new(left), right: Box::new(right) } }
        }
    }
}

/// The count `expr` reads, when it is a read of the root that is a count
/// of a name written out ([`Counts`]), `counts` holding the root's reads
/// by position.
fn count_of<'w>(counts: &'w [Option<Counts>], expr: &out::Expr) -> Option<&'w Counts> {
    let out::ExprKind::Read(out::Read::Asked(index)) = expr.kind else { return None };
    counts.get(index)?.as_ref()
}

/// How a place names what runs ([`Checker::runnable_verdict`]): where it
/// is written, whether it is run with the values it takes (written with
/// them, or with none written), whether an action prop runs there, and the
/// ways the place offers.
#[derive(Clone, Copy)]
struct Runs {
    at: Span,
    with_values: bool,
    props: bool,
    offer: Offer,
}

/// What a place where a mutation of the root is named gives `name`, where
/// the resolver finds `found` ([`Verdict`]): a mutation is taken; a name of
/// another kind is refused for what it is.
pub(super) fn mutation_verdict(name: &str, found: Found) -> Verdict {
    match found {
        Found::Nothing | Found::Member(Member::Mutation(_)) | Found::Item(Item::Broken) => Verdict::Takes,
        _ => Verdict::Role(Role {
            kind: ids::NAME_WRONG_ROLE,
            does: format!(", and an answer lands in a `{}` of the root", words::MUTATION),
            fix: Remedy::written(Written::NotMutation, format!("Name a mutation of the root here, or declare one: `{} {name}: Answer`.", words::MUTATION)),
        }),
    }
}

/// `source.sent` of `name`, at `at`: a source is asked by a resource,
/// never sent.
fn source_sent_said(at: Span, name: &str) -> Said {
    let message = format!(
        "`{name}` is a `{}`, which a `{}` of the root asks and asks again as what it reads changes; no line sends it",
        words::SOURCE,
        words::RESOURCE
    );
    Said { at, kind: ids::SOURCE_SENT, message, fix: ids::SOURCE_SENT.remedy() }
}

/// `flow.outside_root` of `name`, at `at`: only the root runs it.
fn outside_root_said(at: Span, name: &str) -> Said {
    let message = format!("only the root runs `{name}`: declare an `action` prop and let the root hand the action in");
    Said { at, kind: ids::FLOW_OUTSIDE_ROOT, message, fix: ids::FLOW_OUTSIDE_ROOT.remedy() }
}

/// `name.hides_state` of `name`, at `at`: a value the action receives
/// hides a state of the same name ([`Checker::hides_state`]).
fn hides_state_said(at: Span, name: &str) -> Said {
    let message = format!("`{name}` reaches the value this action receives, and a state of the same name is hidden behind it, so this line cannot write the state");
    let fix = Remedy::written(
        Written::HidesState,
        format!("Rename the value this action receives, such as `new_{name}`, and read it by that name, so `{name}` reaches the state."),
    );
    Said { at, kind: ids::NAME_HIDES_STATE, message, fix }
}
