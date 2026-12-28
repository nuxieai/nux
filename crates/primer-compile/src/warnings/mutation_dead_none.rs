//! `mutation.dead_none`: an action invoked only as a mutation's `then`
//! matches that mutation with a non-empty `case none` arm, which never runs
//! on transport failure.

use std::borrow::Cow;

use primer_plan::{ActionId, Fill, Tables};

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, ExprKind, Pattern, Read, Step};
use crate::refusals::{File, Mark};

const WARNED: &str = "\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  state offline = false
  mutation pong: Pong  then done  else failed_ping
  action done
    match pong
      case some(res)
        good = res.ok
      case none
        offline = true
  action failed_ping
    offline = true
";

const QUIET: &str = "\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  state offline = false
  mutation pong: Pong  then done  else failed_ping
  action done(res: Pong)
    good = res.ok
  action failed_ping
    offline = true
";

/// An action invoked exclusively as a mutation's `then` matches that same
/// mutation with a non-empty `case none` arm.
pub const KIND: Kind = Kind {
    id: "mutation.dead_none",
    rule: "A mutation's `then` runs only when an answer lands; a non-empty `case none` inside an exclusive `then` handler never runs on transport failure.",
    fix: "Move offline/error handling into `else <action>` and accept the unwrapped shape on `then`.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "case none\n        offline = true", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Marks root actions that have any caller other than a single mutation's
/// `then`, plus counts how many mutation `then` clauses name each root action.
fn root_action_exclusivity(program: &Checked, tables: &Tables, meter: &Meter) -> (Vec<usize>, Vec<bool>) {
    let Some(root) = program.components.get(program.root.0) else {
        return (Vec::new(), Vec::new());
    };
    let mut then_counts = vec![0usize; root.actions.len()];
    let mut other_caller = vec![false; root.actions.len()];
    let mut mark_other_id = |id: ActionId| {
        if let Some(slot) = other_caller.get_mut(usize::try_from(id.0).unwrap_or(usize::MAX)) {
            *slot = true;
        }
    };
    for entry in meter.each(&tables.entries) {
        mark_other_id(entry.action);
        if let Some(else_) = entry.else_ {
            mark_other_id(else_);
        }
    }
    for task in meter.each(&tables.tasks) {
        mark_other_id(task.action);
        if let Some(else_) = task.else_ {
            mark_other_id(else_);
        }
    }
    for route in meter.each(&tables.routes) {
        if let Some(close) = route.close {
            mark_other_id(close);
        }
    }
    for sr in meter.each(&tables.stack_routes) {
        if let Some(end) = sr.presentationend {
            mark_other_id(end);
        }
    }
    for rp in meter.each(&tables.route_props) {
        if let Fill::Action { action, .. } = rp.fill {
            mark_other_id(action);
        }
    }
    for sp in meter.each(&tables.stack_props) {
        if let Fill::Action { action, .. } = sp.fill {
            mark_other_id(action);
        }
    }
    for m in meter.each(&tables.mutations) {
        if let Some(then) = m.then
            && let Some(slot) = then_counts.get_mut(usize::try_from(then.0).unwrap_or(usize::MAX))
        {
            *slot = slot.saturating_add(1);
        }
        if let Some(else_action) = m.else_action {
            mark_other_id(else_action);
        }
    }
    // Also mark direct `Step::Action` calls inside root actions, which are
    // inlined during lowering and therefore absent from `tables`.
    for action in meter.each(&root.actions) {
        let mut stack: Vec<&Step> = action.steps.iter().rev().collect(); // unmetered: charged as popped
        while let Some(step) = stack.pop() {
            if !meter.charge(1) {
                return (then_counts, other_caller);
            }
            match step {
                Step::Action { action: callee, .. } => {
                    if let Some(slot) = other_caller.get_mut(*callee) {
                        *slot = true;
                    }
                }
                Step::If { then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise {
                        stack.extend(otherwise.iter().rev()); // unmetered: charged as popped
                    }
                    stack.extend(then.iter().rev()); // unmetered: charged as popped
                }
                Step::Match { cases, .. } => {
                    for case in cases.iter().rev() { // unmetered: charged as popped
                        stack.extend(case.steps.iter().rev()); // unmetered: charged as popped
                    }
                }
                _ => {}
            }
        }
    }
    (then_counts, other_caller)
}

pub(super) fn find(program: &Checked, tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else {
        return Vec::new();
    };
    if root.mutations.is_empty() {
        return Vec::new();
    }
    let (then_counts, other_caller) = root_action_exclusivity(program, tables, meter);
    let mut out = Vec::new();
    for (mut_idx, mutation) in meter.each(root.mutations.iter().enumerate()) {
        let Some(then_idx) = mutation.then else {
            continue;
        };
        // Only warn when `then_idx` is exclusively invoked by this single `then`.
        if then_counts.get(then_idx).copied().unwrap_or(0) != 1 || other_caller.get(then_idx).copied().unwrap_or(true) {
            continue;
        }
        let Some(action) = root.actions.get(then_idx) else {
            continue;
        };
        // Walk all steps in `action`: `Step::Clear` (`m = none`) only queues a
        // request applied after the whole action body executes against the
        // pre-action snapshot (`transaction.rs::transact_inner`), so every
        // `match m` in an exclusive `then` still reads the landed answer.
        let mut stack: Vec<&Step> = action.steps.iter().rev().collect(); // unmetered: charged as popped
        while let Some(step) = stack.pop() {
            if !meter.charge(1) {
                break;
            }
            match step {
                Step::Match { subject, cases, .. } => {
                    if matches!(&subject.kind, ExprKind::Read(Read::Mutation(m)) if *m == mut_idx) {
                        for case in meter.each(cases) {
                            if matches!(case.pattern, Pattern::None | Pattern::NotGiven) && !case.steps.is_empty() {
                                out.push(Warned {
                                    file: root.file.0,
                                    at: case.span,
                                    kind: KIND,
                                    message: format!(
                                        "`case none` on `{}` inside `{}` never runs on transport failure because `then` only runs when an answer lands",
                                        mutation.name.text, action.name.text
                                    ),
                                    fix: Cow::Borrowed(KIND.fix),
                                    write: None,
                                    also: Vec::new(),
                                });
                            }
                        }
                    }
                    for case in cases.iter().rev() { // unmetered: charged as popped
                        stack.extend(case.steps.iter().rev()); // unmetered: charged as popped
                    }
                }
                Step::If { then, otherwise, .. } => {
                    if let Some(otherwise) = otherwise {
                        stack.extend(otherwise.iter().rev()); // unmetered: charged as popped
                    }
                    stack.extend(then.iter().rev()); // unmetered: charged as popped
                }
                _ => {}
            }
        }
    }
    out
}
