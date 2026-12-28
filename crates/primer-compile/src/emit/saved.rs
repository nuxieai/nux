//! What an action reads once it is no longer there (`persist.missing`).
//!
//! State that is not saved goes back to its starting value when the
//! Experience leaves the person's device. Two kinds of action can run
//! after that: an action a task runs, and a starting action of an
//! Experience that stays alive while no component is showing
//! ([`ComponentDecl::alive_between_screens`]), which can start
//! again while it is alive unless `once` limits it to one start. A
//! starting action is what an `on` line runs. Each read
//! such an action makes of a root state that the finished tables do not
//! save is refused where it is written, in the action whose line it is: an
//! action it runs on a line, and the `then` of a mutation it sends into,
//! are walked as its own. A state is read directly, through a derive, or
//! through a resource that asks a source, whose value and status read what
//! its arguments and its `when` read, as `primer_plan::slots_read` reads
//! them. The router's state is never saved and every starting action
//! writes it, so it is not refused. What a view or a route's props read is
//! read while a component is showing, and is not walked.

use primer_plan::{RowId, Tables};

use super::Emit;
use crate::check::meter::Meter;
use crate::checked::{Call, ComponentDecl, Expr, ExprKind, Frequency, Read, Step, Value};
use crate::refusals::{self as ids, Remedy, Written};
use crate::syntax::Span;
use crate::words;

/// Why an action can run once a state is back at its starting value.
#[derive(Debug, Clone, Copy)]
enum Cause {
    /// The task, by position, runs it: after the Experience has left the
    /// person's device.
    Task(usize),
    /// The starting action, by position, runs it or is it: when the
    /// Experience is already alive.
    Start(usize),
}

/// A read refused: where it is written, the state, the action whose line
/// it is, by position, why that action can run then, and whether a line above it in
/// that action sets the state.
struct Found {
    at: Span,
    state: usize,
    reader: usize,
    cause: Cause,
    set_above: bool,
}

impl Emit<'_> {
    /// Refuses each read of a root state the finished tables `t` do not
    /// save, by an action that can run once the state is back at its
    /// starting value. A root that nothing keeps alive while no component
    /// is showing is not walked.
    pub(super) fn refuse_unsaved_reads(&mut self, t: &Tables) {
        let Some(root) = self.root() else { return };
        if !root.alive_between_screens() {
            return;
        }
        let meter = self.m();
        let router = root.router.as_ref().map(|router| router.state);
        let unsaved: Vec<bool> = meter
            .each(0..root.states.len())
            .map(|state| router != Some(state) && self.slots.get(state).and_then(|slot| t.slots.get(slot.index())).is_some_and(|row| row.in_record && !row.saved))
            .collect();
        if !unsaved.contains(&true) { // unmetered: a flag a state, each charged as it was made
            return;
        }
        let causes = causes(root, meter);
        let values = Values::new(root, unsaved, meter);
        meter.charge(root.states.len());
        let mut set = vec![false; root.states.len()];
        let mut found = Vec::new();
        for (reader, cause) in meter.each(causes.iter().enumerate()) {
            let (Some(cause), Some(action)) = (cause, root.actions.get(reader)) else { continue };
            let mut walk = Walk { root, values: &values, set: &mut set, written: Vec::new(), reader, cause: *cause, found: &mut found, meter };
            walk.steps(&action.steps);
            walk.forget();
        }
        for found in meter.each(found) {
            self.refuse_unsaved_read(root, &found);
        }
    }

    /// The refusal of one read, at its place.
    fn refuse_unsaved_read(&mut self, root: &ComponentDecl, found: &Found) {
        let Some(state) = root.states.get(found.state) else { return };
        // A state that holds an entry may not be saved (`entry.value`):
        // the fix keeps what the action needs in a state that may.
        let entry = self.program.unsaveable(&state.ty);
        let state = state.name.text.as_str();
        let reader = root.actions.get(found.reader).map_or("", |action| action.name.text.as_str());
        let (who, subject) = (format!("`{reader}`"), format!("`{reader}`"));
        let when = match found.cause {
            Cause::Task(task) => {
                let task = root.tasks.get(task).map_or("", |task| task.name.text.as_str());
                format!("`{} {task}` can run it after the Experience has left the person's device", words::TASK)
            }
            Cause::Start(start) if found.reader == start => {
                format!("`{reader}` can run when this Experience is already alive")
            }
            Cause::Start(start) => {
                let start = root.actions.get(start).map_or("", |start| start.name.text.as_str());
                format!("`{start}` can run it when this Experience is already alive")
            }
        };
        let persist = words::PERSIST;
        let why = if entry { "holds an entry, which is not saved".to_string() } else { format!("has no `{persist}`") };
        let mut message = format!("{subject} reads `{state}`, and {when}; `{state}` {why}, so it is back at its starting value by then");
        let fix = if entry && found.set_above {
            message.push_str(&format!(
                ", and this line does not read the value `{reader}` sets above it: every line of an action reads the values from before the action ran"
            ));
            Remedy::written(
                Written::PersistMissingEntrySetAbove,
                format!("Name the value `{reader}` sets with `{}` and read that name.", words::LET),
            )
        } else if entry {
            Remedy::written(
                Written::PersistMissingEntry,
                format!(
                    "Keep what {who} needs in a state of its own marked `{persist}`, set where the entry is kept: `has_kept = true`, `kept_name = e.name`."
                ),
            )
        } else if found.set_above {
            message.push_str(&format!(
                ", and this line does not read the value `{reader}` sets above it: every line of an action reads the values from before the action ran"
            ));
            let ways = [
                format!("to read the value `{reader}` sets, name it with `{}` and read that name", words::LET),
                format!("to read the value from before `{reader}` ran, write `{persist}` last on `{} {state}`", words::STATE),
            ];
            Remedy::one_of(Written::PersistMissingSetAbove, "", &ways, ".")
        } else {
            Remedy::written(
                Written::PersistMissing,
                format!(
                    "Write `{persist}` last on `{} {state}`. To start over each time, keep `{persist}` and set `{state}` back in the action that closes the component.",
                    words::STATE
                ),
            )
        };
        self.at = (root.file, found.at);
        let _ = self.refuse_here(ids::PERSIST_MISSING, message, fix);
    }
}

/// Why each action of `root`, by position, can run once a state is back at
/// its starting value, or none: each task's action, then each starting
/// action that can start again (an `on` line's, but not `on navigate`'s), and every action each of them runs on a
/// line or through the `then` of a mutation it sends into. An action
/// reached from more than one keeps the first.
fn causes(root: &ComponentDecl, meter: &Meter) -> Vec<Option<Cause>> {
    let mut starts: Vec<(usize, Cause)> = meter.each(root.tasks.iter().enumerate()).map(|(index, task)| (task.action, Cause::Task(index))).collect();
    // An opened link's address is heard only while the Experience is
    // open, so its action never runs on values started over.
    starts.extend(meter.each(root.hearings.iter()).filter(|hearing| !hearing.navigate && !matches!(hearing.limit, Frequency::Once)).map(|hearing| (hearing.action, Cause::Start(hearing.action))));
    meter.charge(root.actions.len());
    let mut causes: Vec<Option<Cause>> = vec![None; root.actions.len()];
    for (start, cause) in meter.each(starts) {
        let mut todo = vec![start];
        while let Some(action) = todo.pop() {
            meter.charge(1);
            let Some(slot) = causes.get_mut(action) else { continue };
            if slot.is_some() {
                continue;
            }
            *slot = Some(cause);
            let Some(decl) = root.actions.get(action) else { continue };
            let mut lines: Vec<&[Step]> = vec![&decl.steps];
            while let Some(steps) = lines.pop() { // unmetered: each line is charged as it is walked
                for step in meter.each(steps.iter()) {
                    match step {
                        Step::Action { action, .. } => todo.push(*action),
                        Step::SendInto { mutation, .. } => {
                            if let Some(mutation) = root.mutations.get(*mutation) {
                                todo.extend(mutation.then); // unmetered: at most one `then`
                                todo.extend(mutation.else_action); // unmetered: at most one `else`
                            }
                        }
                        Step::If { then, otherwise, .. } => {
                            lines.push(then);
                            lines.extend(otherwise.as_deref()); // unmetered: at most one
                        }
                        Step::Match { cases, .. } => lines.extend(meter.each(cases.iter().map(|case| case.steps.as_slice()))),
                        _ => {}
                    }
                }
            }
        }
    }
    causes
}

/// For each derive and each resource that asks a source of the root, by
/// position, the first state it reads that is not saved, if any; and which
/// states are not saved.
struct Values {
    unsaved: Vec<bool>,
    derives: Vec<Option<usize>>,
    reads: Vec<Option<usize>>,
}

impl Values {
    /// Worked out in the root's value order, in which each derive and
    /// resource reads only the ones before it, so each is walked once.
    fn new(root: &ComponentDecl, unsaved: Vec<bool>, meter: &Meter) -> Self {
        meter.charge(root.derives.len().saturating_add(root.reads.len()));
        let mut values = Self { unsaved, derives: vec![None; root.derives.len()], reads: vec![None; root.reads.len()] };
        for value in meter.each(root.value_order.iter()) {
            match value {
                Value::State(_) => {}
                Value::Derive(index) => {
                    let first = root.derives.get(*index).and_then(|derive| values.first(&derive.value, meter));
                    if let Some(slot) = values.derives.get_mut(*index) {
                        *slot = first;
                    }
                }
                Value::Read(index) => {
                    let first = root.reads.get(*index).and_then(|read| {
                        meter.each(read.arguments.iter()).find_map(|argument| values.first(&argument.value, meter)).or_else(|| read.when.as_ref().and_then(|when| values.first(when, meter)))
                    });
                    if let Some(slot) = values.reads.get_mut(*index) {
                        *slot = first;
                    }
                }
            }
        }
        values
    }

    /// The state that is not saved which reading `expr` reads, if `expr`
    /// is a read of one, of a derive or of a resource; the outer `None`
    /// when `expr` is none of those.
    fn read_by(&self, expr: &Expr) -> Option<Option<usize>> {
        match &expr.kind {
            ExprKind::Read(read) => match read {
                Read::State(state) => Some(self.unsaved.get(*state).copied().unwrap_or(false).then_some(*state)),
                Read::Derive(index) => Some(self.derives.get(*index).copied().flatten()),
                Read::Asked(index) => Some(self.reads.get(*index).copied().flatten()),
                // A condition's case name is read in its own `match`,
                // whose value matched is walked there; a view gives none
                // to a condition.
                Read::Matched(_)
                | Read::Prop(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Let(_) => None,
            },
            ExprKind::Call(Call::ReadPending(index) | Call::ReadFailed(index) | Call::ReadFailure(index) | Call::Current(index)) => {
                Some(self.reads.get(*index).copied().flatten())
            }
            _ => None,
        }
    }

    /// The first state that is not saved `expr` reads. One node costs a
    /// unit.
    fn first(&self, expr: &Expr, meter: &Meter) -> Option<usize> {
        if !meter.charge(1) {
            return None;
        }
        if let Some(read) = self.read_by(expr) {
            return read;
        }
        let mut found = None;
        expr.each_part(&mut |part| {
            if found.is_none() {
                found = self.first(part, meter);
            }
        });
        found
    }
}

/// The walk of one action's lines in the order written: each read of a
/// state that is not saved, and the states set on the way to it.
struct Walk<'a> {
    root: &'a ComponentDecl,
    values: &'a Values,
    /// Whether each state is set on a line above the one being walked, on
    /// its path through the action.
    set: &'a mut Vec<bool>,
    /// Each state `set` marks, so the walk can leave it clear.
    written: Vec<usize>,
    reader: usize,
    cause: Cause,
    found: &'a mut Vec<Found>,
    meter: &'a Meter,
}

impl Walk<'_> {
    fn steps(&mut self, steps: &[Step]) {
        let meter = self.meter;
        for step in meter.each(steps.iter()) {
            match step {
                Step::Assign { state, value, .. } => {
                    self.expr(value);
                    self.mark(*state);
                }
                Step::If { condition, then, otherwise, .. } => {
                    self.expr(condition);
                    // What one branch sets is not set on the other's path,
                    // and is set after the `if`.
                    let before = self.written.len();
                    self.steps(then);
                    let then_set = self.written.split_off(before.min(self.written.len()));
                    for state in meter.each(then_set.iter()) {
                        if let Some(slot) = self.set.get_mut(*state) {
                            *slot = false;
                        }
                    }
                    if let Some(otherwise) = otherwise {
                        self.steps(otherwise);
                    }
                    for state in meter.each(then_set) {
                        self.mark(state);
                    }
                }
                Step::Match { subject, cases, .. } => {
                    self.expr(subject);
                    // What one case sets is not set on another's path,
                    // and is set after the `match`.
                    let mut sets = Vec::new();
                    for case in meter.each(cases.iter()) {
                        let before = self.written.len();
                        self.steps(&case.steps);
                        let case_set = self.written.split_off(before.min(self.written.len()));
                        for state in meter.each(case_set.iter()) {
                            if let Some(slot) = self.set.get_mut(*state) {
                                *slot = false;
                            }
                        }
                        sets.extend(meter.each(case_set));
                    }
                    for state in meter.each(sets) {
                        self.mark(state);
                    }
                }
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => {}
                Step::Haptic { preset, intensity, .. } => {
                    self.expr(preset);
                    if let Some(intensity) = intensity {
                        self.expr(intensity);
                    }
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    for argument in meter.each(arguments.iter()) {
                        self.expr(&argument.value);
                    }
                }
                Step::Let { value, .. } => self.expr(value),
                Step::Action { action, arguments, .. } => {
                    for argument in meter.each(arguments.iter()) {
                        self.expr(argument);
                    }
                    // Its writes land with this action's, so a line after
                    // it reads the values from before them too.
                    let writes = self.root.actions.get(*action).map_or(&[][..], |action| action.writes.as_slice());
                    for state in meter.each(writes.iter()) {
                        self.mark(*state);
                    }
                }
                Step::Prop { arguments, .. } => {
                    for argument in meter.each(arguments.iter()) {
                        self.expr(argument);
                    }
                }
            }
        }
    }

    /// Each read in `expr` of a state that is not saved, where it is
    /// written. One node costs a unit.
    fn expr(&mut self, expr: &Expr) {
        if !self.meter.charge(1) {
            return;
        }
        match self.values.read_by(expr) {
            Some(Some(state)) => {
                let set_above = self.set.get(state).copied().unwrap_or(false);
                self.found.push(Found { at: expr.span, state, reader: self.reader, cause: self.cause, set_above });
            }
            Some(None) => {}
            None => expr.each_part(&mut |part| self.expr(part)),
        }
    }

    fn mark(&mut self, state: usize) {
        if let Some(slot) = self.set.get_mut(state)
            && !*slot
        {
            *slot = true;
            self.written.push(state);
        }
    }

    /// Leaves `set` clear for the next action.
    fn forget(&mut self) {
        let meter = self.meter;
        for state in meter.each(self.written.drain(..)) {
            if let Some(slot) = self.set.get_mut(state) {
                *slot = false;
            }
        }
    }
}
