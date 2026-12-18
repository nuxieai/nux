//! `move.nothing_flies`: a component a `move` row presents that flies no
//! element over any component that can be beneath it, itself included
//! ([`crate::emit::moves`]). Each of its steps plays the plain fade, so the
//! row shows it as `fade` would, and `fade` is the edit.

use std::borrow::Cow;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, Presentation};
use crate::emit::moves;
use crate::refusals::{Edit, File, Mark};

/// The program the row's example gets the warning in: `Checkout` names no
/// `id`, so nothing of it flies over `Plans`, or over itself.
const WARNED: &str = concat!(
    "\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  view
",
    // On a line of its own, so the emitter's test of its loops reads it
    // as text.
    "    for e in stack(nav) key=e.id\n",
    "      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"move\"

component Plans
  props
    choose: action

  view
    column
      text \"Choose a plan\"
      button id=\"plan\" press=choose
        text \"Yearly\"

component Checkout
  props
    close: action

  view
    column
      text \"Billed once a year.\"
      button press=close
        text \"Back\"
",
);

/// The same program with `fade` in place of `move`.
const QUIET: &str = concat!(
    "\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  view
",
    // On a line of its own, so the emitter's test of its loops reads it
    // as text.
    "    for e in stack(nav) key=e.id\n",
    "      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"fade\"

component Plans
  props
    choose: action

  view
    column
      text \"Choose a plan\"
      button id=\"plan\" press=choose
        text \"Yearly\"

component Checkout
  props
    close: action

  view
    column
      text \"Billed once a year.\"
      button press=close
        text \"Back\"
",
);

pub(crate) const KIND: Kind = Kind {
    id: "move.nothing_flies",
    rule: "A `move` row flies each element its component and the page beneath both name with the same `id`. A component none of whose elements can fly fades in, as a `fade` row shows it.",
    fix: "Write `\"fade\"`, or give an element of the component and one of the page beneath the same `id`.",
    warned: Example { files: &[File { path: "main.pr", text: WARNED }], root: "main", at: Mark { file: "main", text: "\"move\"", nth: 0 }, assets: &[] },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Each component a `move` row presents whose steps all fly nothing,
/// warned at the first row that presents it with `move`.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let Some(root) = program.components.get(program.root.0) else { return Vec::new() };
    let Some(router) = &root.router else { return Vec::new() };
    let found = moves::of(program, meter);
    let mut warned = Vec::new();
    for upper in meter.each(&found.upper) {
        if meter.each(&upper.steps).any(|over| !over.pairs.is_empty()) {
            continue;
        }
        let row = meter.each(&router.routes).find(|route| route.component == upper.component && route.presentation == Presentation::Move);
        let Some(at) = row.and_then(|route| route.presentation_at) else { continue };
        let Some(name) = program.components.get(upper.component.0).map(|decl| decl.name.text.as_str()) else { continue };
        // The ids it could share: each the components beneath it name.
        let mut ids: Vec<&str> = Vec::new();
        for over in meter.each(&upper.steps) {
            if over.beneath == upper.component {
                continue;
            }
            for id in meter.each(moves::flyable(program, over.beneath, meter)) {
                meter.charge(ids.len());
                if !ids.contains(&id) { // unmetered: charged above
                    ids.push(id);
                }
            }
        }
        meter.charge(ids.len().saturating_add(name.len()));
        let fix = if ids.is_empty() {
            Cow::Borrowed(KIND.fix)
        } else {
            let named: Vec<String> = meter.each(&ids).map(|id| format!("`{id}`")).collect();
            // unmetered: charged above, one for each id
            Cow::Owned(format!("Write `\"fade\"`, or give an element of `{name}` the `id` of one of the page beneath: {}.", named.join(", ")))
        };
        warned.push(Warned {
            file: root.file.0,
            at,
            kind: KIND,
            message: format!("`{name}` arrives with `move`, but none of its elements has an `id` that can fly, so nothing flies and it fades in."),
            fix,
            write: Some(Edit { at, text: "\"fade\"".to_string() }),
            also: Vec::new(),
        });
    }
    warned
}
