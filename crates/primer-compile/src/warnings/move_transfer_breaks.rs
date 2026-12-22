//! `move.transfer_breaks`: a `transferable` component that no step it is
//! paired on can carry ([`crate::emit::moves::carry`]). On each of them two
//! copies fly and the arriving one starts fresh, as they would were it not
//! marked, so the mark does nothing.
//!
//! It is admitted under the table's rule because the edit is right for
//! every program it fires on: it removes the mark, and a mark no step
//! carries changes nothing the program does, so the edited program behaves
//! as the warned one did, and says so. The author who meant the component
//! to be carried reads in the fix how to pair it so it is. The edit is the
//! mark and not an `id`, because removing the mark is the one edit that
//! changes nothing on screen: removing an `id` would stop its element
//! flying.
//!
//! It is silent for a marked component some step carries, though another
//! step pairs it with something else: that pair flies two copies as an
//! unmarked one would, and the mark still carries on the first. It is
//! silent for one never paired: a use inside an `if` or a `for` of a page,
//! or inside another component's view, is in no pair, and one inside a
//! carried use travels inside it.

use std::borrow::Cow;
use std::collections::BTreeMap;

use primer_plan::Tables;

use super::{Example, Kind, Warned};
use crate::check::meter::Meter;
use crate::checked::{Checked, ComponentId};
use crate::emit::moves::{self, Carry, Marked, Thing};
use crate::refusals::{Edit, File, Mark};
use crate::syntax::Span;

/// The opening every program of the row shares: `Plans`, then `Checkout`
/// arriving over it with `move`.
macro_rules! shop {
    () => {
        concat!(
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
            // On a line of its own, so the emitter's test of its loops reads
            // it as text.
            "    for e in stack(nav) key=e.id\n",
            "      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"custom\"

component Plans
  props
    choose: action

  view
    column
      Progress shared-element=\"progress\"
      button press=choose
        text \"Yearly\"

component Checkout
  props
    close: action

  view
    column
      row shared-element=\"progress\"
        text \"Step 2 of 2\"
      button press=close
        text \"Back\"
"
        )
    };
}

/// The program the row's example gets the warning in: `Plans` uses the
/// marked `Progress` with the `id` "progress", and in `Checkout` that `id`
/// names a `row`, so two copies fly.
const WARNED: &str = concat!(
    shop!(),
    "
component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`
"
);

/// The same program with the mark removed.
const QUIET: &str = concat!(
    shop!(),
    "
component Progress
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`
"
);

pub(crate) const KIND: Kind = Kind {
    id: "move.transfer_breaks",
    rule: "A `transferable` component is carried as one living instance only between two uses of it with the same `shared-element=`, each outside every other element that flies. Paired any other way, two copies fly and the arriving one starts fresh.",
    fix: "Use the component with the same `shared-element=` on both pages, outside every other element that flies, or remove `transferable` from it.",
    warned: Example { files: &[File { path: "main.pr", text: WARNED }], root: "main", at: Mark { file: "main", text: "transferable", nth: 0 }, assets: &[], targets: &[] },
    quiet: &[File { path: "main.pr", text: QUIET }],
};

/// Each `transferable` component paired on some step and carried on none,
/// warned once at its mark: with the other thing a pair names it with when
/// one does, else with the element that flies as two copies it rides.
pub(crate) fn find(program: &Checked, _tables: &Tables, meter: &Meter) -> Vec<Warned> {
    let found = moves::of(program, meter);
    let mut by: BTreeMap<ComponentId, Vec<&Marked<'_>>> = BTreeMap::new();
    for marked in meter.each(&found.marked) {
        by.entry(marked.component).or_default().push(marked);
    }
    let mut warned = Vec::new();
    for (component, ends) in meter.each(&by) {
        if meter.each(ends).any(|end| end.carry == Carry::Carried) {
            continue;
        }
        let Some(decl) = program.components.get(component.0) else { continue };
        let Some(mark) = decl.transferable else { continue };
        let name = decl.name.text.as_str();
        let page = |end: &Marked<'_>| program.components.get(end.other_page.0).map_or("", |page| page.name.text.as_str());
        let mut others: Vec<&Marked<'_>> = Vec::new();
        for end in meter.each(ends) {
            meter.charge(others.len());
            if end.carry == Carry::OtherThing && !others.iter().any(|seen| seen.other_page == end.other_page && seen.id == end.id) { // unmetered: charged above
                others.push(end);
            }
        }
        let (message, fix) = if let Some(first) = others.first() {
            let what = match first.other {
                Thing::Element(element) => format!("a `{}`", element.tag.text),
                Thing::Use(used) => format!("a use of `{}`", used.name.text),
            };
            let more = match others.len().saturating_sub(1) {
                0 => String::new(),
                1 => ", and 1 other page names something else too".to_string(),
                n => format!(", and {n} other pages name something else too"),
            };
            (
                format!("`{name}` is `transferable`, but it is never carried: in `{}`, the shared-element \"{}\" names {what}{more}, so two copies fly.", page(first), first.id),
                format!("Use `{name}` with this `shared-element` on both pages, or remove `transferable` from `{name}`."),
            )
        } else if let Some(parent) = meter.each(ends).find_map(|end| match end.carry {
            Carry::Rides(parent) => Some(parent),
            _ => None,
        }) {
            (
                format!("`{name}` is `transferable`, but it is inside the element with shared-element \"{parent}\", which flies as two copies, so `{name}` is never carried and flies as two copies with it."),
                format!(
                    "Move the use out of the element with shared-element \"{parent}\", or remove that element's `shared-element`, so `{name}` is carried. If two copies are what you want, remove `transferable` from `{name}`."
                ),
            )
        } else {
            continue;
        };
        meter.charge(message.len().saturating_add(fix.len()));
        warned.push(Warned {
            file: decl.file.0,
            at: mark,
            kind: KIND,
            message,
            fix: Cow::Owned(fix),
            write: Some(Edit { at: Span::new(decl.name.span.end, mark.end), text: String::new() }),
            also: Vec::new(),
        });
    }
    warned
}
