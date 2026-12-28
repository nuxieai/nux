//! `mutation.unhandled_failure`: a mutation with `then` but no `else` whose
//! transport failures are never observed via `failed(m)` or `failure(m)`.

use std::borrow::Cow;

use primer_plan::{Instr, Tables};

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::Checked;
use crate::refusals::{File, Mark};

const WARNED: &str = "\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  mutation pong: Pong  then done
  action done(res: Pong)
    good = res.ok
";

const QUIET: &str = "\
shape Pong
  ok: boolean

send ping(): Pong  needs client

component App
  state good = false
  state err = \"\"
  mutation pong: Pong  then done  else on_fail
  action done(res: Pong)
    good = res.ok
  action on_fail(f: Failure)
    err = f.message
";

/// A mutation declares `then` without `else`, and neither `failed(m)` nor
/// `failure(m)` is read anywhere in the root component.
pub const KIND: Kind = Kind {
    id: "mutation.unhandled_failure",
    rule: "A `mutation` with `then` does not run `then` on transport failure; handle failures with `else <action>` or read `failed(m)` / `failure(m)`.",
    fix: "Add `else <action>` on the mutation, or surface `failed(m)` / `failure(m)` in a derive or view.",
    warned: Example {
        files: &[File { path: "main.pr", text: WARNED }],
        root: "main",
        at: Mark { file: "main", text: "pong", nth: 0 },
        assets: &[],
        targets: &[],
    },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

pub(super) fn find(program: &Checked, tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else {
        return Vec::new();
    };
    if root.mutations.is_empty() {
        return Vec::new();
    }
    let mut handled = vec![false; tables.mutations.len()];
    for instr in meter.each(&tables.code) {
        match *instr {
            Instr::MutationFailed(id) | Instr::MutationFailure { mutation: id, .. } => {
                if let Some(slot) = handled.get_mut(usize::try_from(id.0).unwrap_or(usize::MAX)) {
                    *slot = true;
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (idx, mutation) in meter.each(root.mutations.iter().enumerate()) {
        if mutation.then.is_none() || mutation.else_action.is_some() {
            continue;
        }
        if handled.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let name = &mutation.name.text;
        out.push(Warned {
            file: root.file.0,
            at: mutation.name.span,
            kind: KIND,
            message: format!(
                "`{name}` has `then` without `else`, and neither `failed({name})` nor `failure({name})` is read"
            ),
            fix: Cow::Borrowed(KIND.fix),
            write: None,
            also: Vec::new(),
        });
    }
    out
}
