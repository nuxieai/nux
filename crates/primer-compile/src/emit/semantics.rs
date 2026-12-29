//! What a screen reader is told of a view: the engine's own semantic
//! record for each element that shows text, each `button`, each `image`,
//! and each element with a `role=`.
//!
//! **The rule.** An element is read by its `label=` while the label has
//! words, and by what it shows while the label is empty, at every moment
//! and however the label is written. What it shows: a text's own words; a
//! `button`'s, and a container's read as one ([`ElementDecl::read_as_button`]),
//! what the engine folds in from beneath it: the words of each text beneath
//! that is not hidden, else the label of the first image, up to each
//! button beneath, which is read on its own. Every record below follows
//! from it:
//!
//! | Element | No label, or a label written out empty | A label written out with words | A label the machine writes |
//! |---|---|---|---|
//! | Shows text | a record under its text, no role and no label: the engine reads the words it draws, again whenever they are written | role text, the label | the label while it is not empty, else the words, one value the machine writes to the record's label and role ([`spoken`], [`primer_plan::property::ValueKind::TextRole`]): no role while both are empty |
//! | `button`, `role="button"`, `button role="radio"` | a record under its box, no label: the engine names it by the texts beneath, and reads them as part of it | the label; each text beneath is hidden | the label; each text beneath is hidden while it is not empty |
//! | `image`, `role="image"` | a record under its box, hidden: neither it nor what it holds is read | role image, the label; each record beneath is hidden | role image, the label; hidden while the label is empty; each record beneath is hidden |
//! | `role="group"`, `role="radiogroup"` | a record under its box, no label: what it holds is read | the label, then what it holds | the label, then what it holds |
//! | `input` | a record under its box, role text field, the label: the engine reads the text in the field as its value | the same | the same |
//! | A `role=` the machine works out | each row above for the role it is now: the machine writes the record's role and its trait (a button's) | the same | the same |
//!
//! A radio is a button's record with the radio's role, and its checked
//! state with the checkable trait. A container's `label=` with no `role=`
//! writes nothing: the container has no record.
//!
//! **Hidden: one answer for the view.** [`heard`] works out, once for each
//! view, every record each element has, the label that names it, and what
//! hides it. A record is hidden while any element above it hides what it
//! holds, or while it hides itself:
//!
//! - an image hides the records nearest beneath it, and its own text's
//!   (the engine leaves out everything under a record that is hidden);
//! - a button, or a container with the button's role, named by its label
//!   while it has words, hides each text beneath it, up to a button
//!   beneath, which is named on its own;
//! - an image with no label, or whose label is empty, hides itself.
//!
//! Each of those is fixed, or holds while a role or a label the machine
//! works out is what it says ([`Atom`]). A record's hidden state is all of
//! them together, one or the other ([`Hidden`]): written in the record
//! when each is fixed, else one binding of the record's own that reads
//! every element it depends on, which the machine writes in the batch that
//! changes any of them ([`HIDDEN_KEY`], [`TEXT_HIDDEN_KEY`]). The checker
//! reads the same answer: a button is refused as unnamed when nothing it
//! holds may give it words at any moment ([`unnamed`]).
//!
//! So a written-out label is decided as it is checked, by its words
//! ([`crate::checked::Expr::words`]); a label the machine writes is
//! decided by the engine's own test of a label, empty or not, in the
//! write that changes it.
//!
//! **What else is written two ways.** `disabled=` on a `button` or an
//! `input`, and
//! `checked=` on a radio: written out true, the record's state; read as the
//! view runs, a binding the machine writes to the same state, in the batch
//! that changes it. A `role=` that may be more than one role: the machine
//! writes the record's role and its trait from the role
//! ([`primer_plan::property::ValueKind::Role`], [`primer_plan::property::ValueKind::Enablable`]).
//! A text's words: written out in the run, or the machine's to write there;
//! the engine reads them from the run either way.
//!
//! **A field the host places.** While the host places the platform's own
//! controls, an `input`'s engine copy is drawn as its box alone and takes
//! no focus, while the record under its box is written as always. There
//! is one reading order, and the host puts the platform's field in it
//! where that record is read. Its `disabled=` is still told as the
//! record's disabled state, which the host reads for the platform field.
//!
//! **An `if`.** A side of an `if` that is hidden is drawn with `display:
//! none`, and the engine leaves out of what it reads everything under an
//! element that takes no space: it is read again when it shows.
//!
//! **A use.** What a screen reader gets of a component used in a view is
//! its own view's, read in its own instance; the engine reads that
//! instance's records beneath the nearest record above its host, or a
//! record under the host itself, and leaves out everything under a record
//! that is hidden. So what hides the records of a use's component written
//! in place hides one record under its host ([`Heard::hiding_of`]): an
//! image above hides it, as it hides the records nearest beneath it; a
//! button above named by its label hides it when the component holds
//! nothing but texts, as it hides each text beneath it. A component that
//! holds a record with a role is read as it is under such a button: its
//! texts are not hidden one by one across the use.

use primer_plan::Value;
use primer_plan::property::semantics::{ROLE_TEXT_FIELD, role_named};

use super::look::{self, Worked, Writer};
use crate::check::meter::Meter;
use crate::checked::{AttributeDecl, Checked, ElementDecl, Expr, ExprKind, ForDecl, Read as Reading, Shown, UseDecl, ViewNode, Words};
use crate::words;

/// A record's `traitFlags` bit that gives it a checked state (Checkable).
pub(super) const CHECKABLE: u32 = 1 << 2;
/// A record's `stateFlags` bit: checked, read only with [`CHECKABLE`].
pub(super) const CHECKED: u32 = 1 << 2;
/// A record's `stateFlags` bit: disabled, read only with
/// [`primer_plan::property::semantics::ENABLABLE`].
pub(super) const DISABLED: u32 = 1 << 6;
/// A record's `stateFlags` bit: hidden from the reader.
pub(super) const HIDDEN: u32 = 1 << 8;
/// A record's `stateFlags` bit: a text field whose text is hidden, which
/// the engine reads with no trait (`SemanticState::OBSCURED`).
pub(super) const OBSCURED: u32 = 1 << 12;

/// The key of the binding the machine writes to the hidden state of an
/// element's record under its box, when what hides it is worked out.
pub(super) const HIDDEN_KEY: &str = "hidden";
/// The key of the binding the machine writes to the hidden state of an
/// element's record under its text, when what hides it is worked out.
pub(super) const TEXT_HIDDEN_KEY: &str = "text hidden";

/// Every role, as a set of their places in [`words::ROLE_WORDS`].
const ALL: u32 = (1 << words::ROLE_WORDS.words.len()) - 1;
/// `image`, as a set of places in [`words::ROLE_WORDS`].
const IMAGE: u32 = 1 << 0;
/// `button`, as a set of places in [`words::ROLE_WORDS`].
const BUTTON: u32 = 1 << 3;
/// The roles the engine reads as pressed, each named on its own by what
/// is beneath it: `button` and `radio`.
const PRESSED: u32 = BUTTON | 1 << 4;

impl ElementDecl {
    /// Whether a screen reader reads it as a button, named by the words
    /// beneath it: a `button`, or a container whose `role=` may be
    /// `button`.
    pub(crate) fn read_as_button(&self) -> bool {
        self.tag.text == words::BUTTON || self.roles & BUTTON != 0
    }

    /// Whether this element prevents descendants (`children`) from contributing
    /// an accessible name to an enclosing button: a nested button/radio
    /// (`PRESSED`) stops the fold, and an element whose role is always `image`
    /// veils every record beneath it.
    pub(crate) fn hides_children_from_button(&self) -> bool {
        let roles = self.record_roles();
        self.read_as_button() || (roles != 0 && (roles & !PRESSED == 0 || roles & !IMAGE == 0))
    }

    /// Its `checked=`, a `boolean`, on a `button role="radio"`.
    pub(crate) fn checked(&self) -> Option<&Expr> {
        match self.attribute(words::CHECKED)? {
            Shown::Bound(expr) | Shown::Fixed(expr) => Some(expr),
            _ => None,
        }
    }

    /// Its attribute named `name`, of those that are not the look's.
    pub(crate) fn attribute(&self, name: &str) -> Option<&Shown> {
        self.attributes.iter().find(|attribute| attribute.name.text == name).map(|attribute| &attribute.value) // unmetered: charged when checked
    }

    /// The roles the record under its box may be, as a set of their
    /// positions in [`words::ROLE_WORDS`]: a `button`'s, and an `image`'s, a
    /// `symbol`'s and an `svg`'s, each an image named by its `label` and skipped with
    /// none, with no `role=`; the roles its `role=` may take; and none
    /// when it has no record.
    fn record_roles(&self) -> u32 {
        let roles = self.roles & ALL;
        match self.tag.text.as_str() {
            _ if roles != 0 => roles,
            words::BUTTON => BUTTON,
            words::IMAGE | words::SYMBOL | words::SVG => IMAGE,
            _ => 0,
        }
    }

    /// Its `label=`, when its words may be non-empty ([`Expr::words`]): an
    /// empty label, or one of spaces, names nothing.
    pub(crate) fn label(&self) -> Option<&Expr> {
        match self.attribute(words::LABEL)? {
            Shown::Bound(expr) | Shown::Fixed(expr) if expr.words() == Words::May => Some(expr),
            _ => None,
        }
    }
}

impl Expr {
    /// The values of an enum this value may be, as a set of their
    /// positions: the one value written, each a choice may give, and every
    /// value for anything read or worked out. An enum has at most 32 values
    /// a place asks this of ([`words::ROLE_WORDS`]).
    pub(crate) fn cases(&self) -> u32 {
        match &self.kind {
            ExprKind::Read(read) => match read {
                Reading::Value { value, .. } => u32::try_from(*value).ok().and_then(|value| 1_u32.checked_shl(value)).unwrap_or(u32::MAX),
                // Read as the view runs: any value. A case name may be any
                // value what was matched may be, which is every value here.
                Reading::Matched(_)
                | Reading::Prop(_)
                | Reading::State(_)
                | Reading::Derive(_)
                | Reading::Parameter(_)
                | Reading::Fact(_)
                | Reading::Resource(_)
                | Reading::AppOpen
                | Reading::Mutation(_)
                | Reading::Asked(_)
                | Reading::Let(_) => u32::MAX,
            },
            ExprKind::If { then, otherwise, .. } => then.cases() | otherwise.cases(),
            // unmetered: each case once, charged when checked
            ExprKind::Match { cases, .. } => cases.iter().fold(0, |all, case| all | case.value.cases()),
            // A value turned to another enum is at another position there.
            _ => u32::MAX,
        }
    }
}

/// What a screen reader is told of one element: the record under its
/// text, and the record under its box when it has a role.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Read<'e> {
    /// Its text's record, when it shows text, and the label that names
    /// it, for an element with no record of its own: the label of one
    /// that has names that record.
    pub(super) text: Option<Option<&'e Expr>>,
    pub(super) record: Option<Record<'e>>,
}

/// The record under an element's box: a `button`'s, an `image`'s, or a
/// container's with a `role=`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Record<'e> {
    pub(super) role: Role,
    /// The `label=` that names it.
    pub(super) label: Option<&'e Expr>,
    /// Its `disabled=`, when given.
    pub(super) disabled: Option<&'e Expr>,
    /// Its `checked=`, when given, on a radio.
    pub(super) checked: Option<&'e Expr>,
    /// Whether it may be read as a button, named by the texts beneath it.
    pub(super) names: bool,
}

/// A record's role.
#[derive(Debug, Clone, Copy)]
pub(super) enum Role {
    /// The one role it has, the engine's.
    Written(u32),
    /// A `role=` that may be more than one role, which the machine works
    /// out ([`attribute`]).
    Worked,
}

/// What a screen reader is told of `element`.
pub(super) fn read(element: &ElementDecl) -> Read<'_> {
    if element.run {
        return Read::default();
    }
    let disabled = match &element.disabled {
        Some(Shown::Bound(expr) | Shown::Fixed(expr)) => Some(expr),
        _ => None,
    };
    // An `input`'s record is a text field's, named by its label; the text
    // in it is its value, not its words.
    if element.tag.text == words::INPUT {
        let record = Record { role: Role::Written(ROLE_TEXT_FIELD), label: element.label(), disabled, checked: None, names: false };
        return Read { text: None, record: Some(record) };
    }
    if element.tag.text == words::TOGGLE {
        let record = Record { role: Role::Written(primer_plan::property::semantics::ROLE_SWITCH), label: element.label(), disabled, checked: element.checked(), names: false };
        return Read { text: None, record: Some(record) };
    }
    if element.tag.text == words::SLIDER {
        let record = Record { role: Role::Written(primer_plan::property::semantics::ROLE_SLIDER), label: element.label(), disabled, checked: None, names: false };
        return Read { text: None, record: Some(record) };
    }
    if element.tag.text == words::SELECT {
        let record = Record { role: Role::Written(primer_plan::property::semantics::ROLE_BUTTON), label: element.label(), disabled, checked: None, names: false };
        return Read { text: None, record: Some(record) };
    }
    if element.tag.text == words::OPTION {
        return Read::default();
    }
    if element.tag.text == words::PROGRESS {
        let record = Record { role: Role::Written(primer_plan::property::semantics::ROLE_PROGRESS_BAR), label: element.label(), disabled: None, checked: None, names: false };
        return Read { text: None, record: Some(record) };
    }
    // A `video`, `canvas`, or `scene3d` has no semantic record of its own unless given a
    // `label=`; when labeled, it reads as that label with no invented role.
    if element.tag.text == words::VIDEO
        || element.tag.text == crate::library::CANVAS
        || element.tag.text == crate::library::SCENE3D
    {
        let record = element.label().map(|label| Record { role: Role::Written(0), label: Some(label), disabled: None, checked: None, names: false });
        return Read { text: None, record };
    }
    let roles = element.record_roles();
    let role = match roles.count_ones() {
        0 => None,
        1 => words::ROLE_WORDS.words.get(roles.trailing_zeros() as usize).and_then(|word| role_named(word)).map(Role::Written),
        _ => Some(Role::Worked),
    };
    let label = element.label();
    let record = role.map(|role| Record {
        role,
        label,
        disabled,
        checked: element.checked(),
        names: element.read_as_button(),
    });
    // A label names a text's record only on a `text`: on any other tag
    // with no record of its own it is not read.
    let has_text = element.content.is_some() || element.paragraph();
    let text = has_text.then(|| if record.is_some() || element.tag.text != words::TEXT { None } else { label });
    Read { text, record }
}

/// What a screen reader gets of each element of a view, in the view's
/// order (each side of an `if` in turn): the one answer the checker and
/// the records both read ([`heard`]).
pub(crate) struct Heard<'e> {
    rows: Vec<Row<'e>>,
    /// Each use of the view, in its order, and what hides the record
    /// under its host.
    uses: Vec<(&'e UseDecl, Hidden)>,
    /// Each `children` placement in the view: its parent row, what hides text
    /// folded from passed content beneath it, its slot name (`None` = default),
    /// and its fallback children.
    children: Vec<(Option<usize>, Hidden, Option<String>, &'e [ViewNode])>,
}

/// One node waiting to be read, in the element at its place among the
/// rows, under what hides the records nearest beneath it (an image's
/// veil) and each text beneath it (a button's).
enum Pending<'e> {
    Element(&'e ElementDecl, Option<usize>, Hidden, Hidden),
    Use(&'e UseDecl, Hidden, Hidden),
    Children(Option<usize>, Hidden, Hidden, Option<String>, &'e [ViewNode]),
}

/// One element: its records, the label that reaches them, and what hides
/// each.
pub(crate) struct Row<'e> {
    element: &'e ElementDecl,
    /// The place of the element it is in, among the rows.
    parent: Option<usize>,
    /// The roles the record under its box may be ([`ElementDecl::record_roles`]):
    /// none when it has no such record.
    roles: u32,
    /// The label that names one of its records: its box's, else its
    /// text's on a `text`. A label that reaches no record is none.
    label: Option<&'e Expr>,
    /// Whether it is an `input`, whose record under its box is a text
    /// field's, with no role of [`words::ROLE_WORDS`].
    input: bool,
    /// Whether it is a labeled `video`, whose record under its box has
    /// role `0` and hides when its label empties or under a veil.
    video_labeled: bool,
    /// What hides the record under its box.
    pub(crate) hidden: Hidden,
    /// What hides the record under its text, when it shows text.
    pub(crate) text_hidden: Option<Hidden>,
}

/// What hides one record: while any of `ways` holds, each a set of tests
/// that all hold. No way is never; a way of no tests is always.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Hidden {
    ways: Vec<Vec<Atom>>,
}

/// One test a record's hidden state reads, of the element at `at`, and
/// whether it `holds` or does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Atom {
    pub(crate) at: usize,
    pub(crate) test: Test,
    pub(crate) holds: bool,
}

/// What an [`Atom`] reads of its element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Test {
    /// Its role is one of these, as a set of their places in
    /// [`words::ROLE_WORDS`].
    Role(u32),
    /// The label that names its record has words.
    Labeled,
}

/// A test decided as the view is written, or one the machine reads.
#[derive(Debug, Clone, Copy)]
enum Known {
    Is(bool),
    Reads(Atom),
}

impl Known {
    fn not(self) -> Known {
        match self {
            Known::Is(is) => Known::Is(!is),
            Known::Reads(atom) => Known::Reads(Atom { holds: !atom.holds, ..atom }),
        }
    }
}

impl Hidden {
    /// Hidden while every one of `tests` holds.
    fn all(meter: &Meter, tests: &[Known]) -> Hidden {
        let mut way = Vec::new();
        for test in meter.each(tests) {
            match test {
                Known::Is(true) => {}
                Known::Is(false) => return Hidden::default(),
                Known::Reads(atom) => way.push(*atom),
            }
        }
        Hidden { ways: vec![way] }
    }

    /// Hidden while this is and `test` holds too.
    fn and(&self, meter: &Meter, test: Known) -> Hidden {
        match test {
            Known::Is(true) => self.clone(),
            Known::Is(false) => Hidden::default(),
            Known::Reads(atom) => {
                let ways = meter
                    .each(&self.ways)
                    .map(|way| {
                        meter.charge(way.len());
                        let mut way = way.clone();
                        way.push(atom);
                        way
                    })
                    .collect();
                Hidden { ways }
            }
        }
    }

    /// Hidden while this is or `other` is.
    fn or(mut self, meter: &Meter, other: Hidden) -> Hidden {
        for way in meter.each(other.ways) {
            meter.charge(self.ways.len());
            if !self.ways.contains(&way) { // unmetered: charged above
                self.ways.push(way);
            }
        }
        self
    }

    /// Hidden at every moment, or at none; `None` when the machine works
    /// it out.
    pub(crate) fn fixed(&self) -> Option<bool> {
        if self.ways.iter().any(Vec::is_empty) { // unmetered: charged as each was built
            Some(true)
        } else if self.ways.is_empty() {
            Some(false)
        } else {
            None
        }
    }

    /// Each way it is hidden: while every test of it holds.
    pub(crate) fn ways(&self) -> &[Vec<Atom>] {
        &self.ways
    }
}

impl<'e> Heard<'e> {
    /// The row of the element at `at`, in its view's order.
    pub(crate) fn row(&self, at: usize) -> Option<&Row<'e>> {
        self.rows.get(at)
    }

    /// What hides the record under the host of `used`, a use of the view:
    /// what would hide its component's records written in place. `None`
    /// for a use the view does not hold.
    pub(crate) fn hiding_of(&self, meter: &Meter, used: &UseDecl) -> Option<&Hidden> {
        meter.charge(self.uses.len());
        self.uses.iter().find(|(one, _)| core::ptr::eq(*one, used)).map(|(_, hidden)| hidden) // unmetered: charged above
    }
}

impl<'e> Row<'e> {
    /// The `role=` of its record that the machine works out, which an
    /// [`Test::Role`] of it reads.
    pub(crate) fn role(&self) -> Option<&'e Expr> {
        match self.element.attribute(words::ROLE)? {
            Shown::Bound(expr) | Shown::Fixed(expr) => Some(expr),
            _ => None,
        }
    }

    /// The label that names its record, which a [`Test::Labeled`] of it
    /// reads.
    pub(crate) fn label(&self) -> Option<&'e Expr> {
        self.label
    }

    /// Whether it may be named by its text: the label that names its
    /// text's record, or its words (or any run of a paragraph), may have
    /// words.
    fn may_speak(&self) -> bool {
        let words = self.element.content.as_ref().is_some_and(|content| content.expr().words() == Words::May)
            || (self.element.paragraph()
                && self.element.children.iter().any(|child| {
                    matches!(child, ViewNode::Element(run) if run.content.as_ref().is_some_and(|content| content.expr().words() == Words::May))
                }));
        words || (self.roles == 0 && self.label.is_some())
    }
}

/// What a screen reader gets of each element of `view`, in its order,
/// and of each use there, whose component `program` holds ([`Heard`]).
pub(crate) fn heard<'e>(meter: &Meter, program: &'e Checked, view: &'e [ViewNode]) -> Heard<'e> {
    let mut roots = Vec::new();
    pushed(meter, &mut roots, view, None, &Hidden::default(), &Hidden::default(), None, None);
    walk(meter, Some(program), None, None, roots)
}

/// Whether a record with a role may be drawn by `view`, in an element of
/// it or in a component it uses, at any depth: a `button`, or an element
/// with a `role=`. One past the deepest a view nests may be.
fn holds_roles(meter: &Meter, program: &Checked, view: &[ViewNode], depth: u32) -> bool {
    if depth > program.max_view_depth() {
        return true;
    }
    meter.each(view).any(|node| match node {
        ViewNode::Element(element) => {
            element.record_roles() != 0
                || matches!(element.tag.text.as_str(), words::INPUT | words::TOGGLE | words::SLIDER | words::SELECT | words::PROGRESS)
                || holds_roles(meter, program, &element.children, depth)
        }
        ViewNode::Use(used) | ViewNode::For(ForDecl { row: used, .. }) => {
            program.components.get(used.component.0).is_none_or(|component| holds_roles(meter, program, &component.view, depth.saturating_add(1)))
                || used
                    .slot_fill
                    .as_ref()
                    .is_some_and(|(fill, _)| program.components.get(fill.0).is_none_or(|component| holds_roles(meter, program, &component.view, depth.saturating_add(1))))
                || (!used.children.is_empty() && holds_roles(meter, program, &used.children, depth))
                || meter.each(&used.named_slots).any(|sf| !sf.nodes.is_empty() && holds_roles(meter, program, &sf.nodes, depth))
        }
        ViewNode::If { then, otherwise, .. } => {
            holds_roles(meter, program, core::slice::from_ref(then.as_ref()), depth) || otherwise.as_deref().is_some_and(|side| holds_roles(meter, program, core::slice::from_ref(side), depth))
        }
        ViewNode::Match { cases, .. } => meter.each(cases).any(|case| holds_roles(meter, program, core::slice::from_ref(case.shows.as_ref()), depth)),
        ViewNode::Children { fallback, .. } => !fallback.is_empty() && holds_roles(meter, program, fallback, depth),
    })
}

/// Whether the `button`, or the container read as one, `element` is named
/// by nothing at any moment: no label with words, and nothing the engine
/// would fold in from beneath it may give it any.
pub(crate) fn unnamed(meter: &Meter, element: &ElementDecl) -> bool {
    if element.label().is_some() {
        return false;
    }
    let heard = walk(meter, None, None, None, vec![Pending::Element(element, None, Hidden::default(), Hidden::default())]);
    // Whether each row's records are out of the fold: under a record
    // that is always pressed, or always hidden.
    let mut out: Vec<bool> = Vec::with_capacity(heard.rows.len());
    for (at, row) in meter.each(heard.rows.iter().enumerate()) {
        let above = row.parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        let stops = at != 0 && row.roles != 0 && (row.roles & !PRESSED == 0 || row.hidden.fixed() == Some(true));
        out.push(above || stops);
        if above || stops {
            continue;
        }
        let image = at != 0 && row.roles & IMAGE != 0 && row.label.is_some();
        let text = row.text_hidden.as_ref().is_some_and(|hidden| hidden.fixed() != Some(true)) && row.may_speak();
        if image || text {
            return false;
        }
    }
    for (parent, hidden, _, _) in meter.each(&heard.children) {
        let above = parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        if !above && hidden.fixed() != Some(true) {
            return false;
        }
    }
    true
}

/// Optional compile-time `has_slot` evaluator supplied by `check::view` so
/// concrete slot-use checks ignore dead branches and evaluate slot-dependent
/// text/label expressions accurately.
pub(crate) struct BranchEval<'a> {
    pub(crate) lookup: &'a dyn Fn(&Option<String>) -> Option<bool>,
    pub(crate) pruned_any: core::cell::Cell<bool>,
}

fn label_words_with_eval(
    meter: &Meter,
    element: &ElementDecl,
    branch_eval: Option<&BranchEval<'_>>,
) -> bool {
    let Some(expr) = element.label() else {
        return false;
    };
    let Some(ev) = branch_eval else {
        return true;
    };
    let (words, folded) = crate::checked::eval_slot_words(expr, ev.lookup, Some(meter), 0);
    if folded {
        ev.pruned_any.set(true);
    }
    words == Words::May
}

fn row_may_speak_with_eval(
    meter: &Meter,
    row: &Row<'_>,
    branch_eval: Option<&BranchEval<'_>>,
) -> bool {
    let Some(ev) = branch_eval else {
        return row.may_speak();
    };
    let eval_expr = |expr: &Expr| -> bool {
        let (words, folded) = crate::checked::eval_slot_words(expr, ev.lookup, Some(meter), 0);
        if folded {
            ev.pruned_any.set(true);
        }
        words == Words::May
    };
    let own_words = row.element.content.as_ref().is_some_and(|c| eval_expr(c.expr()))
        || (row.element.paragraph()
            && meter.each(&row.element.children).any(|child| {
                matches!(child, ViewNode::Element(run) if run.content.as_ref().is_some_and(|c| eval_expr(c.expr())))
            }));
    let text_label = row.roles == 0 && row.label.is_some_and(eval_expr);
    own_words || text_label
}

/// If `element` is an unlabeled button (or pressable container) that has no own
/// visible text or labeled image and relies on one or more visible `children`
/// placeholders (or had a naming branch/expression pruned by `has_slot`) for
/// its accessible name, returns each visible `(slot, fallback)`.
pub(crate) fn button_direct_name_slots<'e>(
    meter: &Meter,
    element: &'e ElementDecl,
    renders_children: &dyn Fn(&UseDecl, Option<&str>) -> bool,
    branch_eval: Option<&BranchEval<'_>>,
) -> Option<Vec<(Option<String>, &'e [ViewNode])>> {
    if !element.read_as_button() || label_words_with_eval(meter, element, branch_eval) {
        return None;
    }
    let heard = walk(
        meter,
        None,
        Some(renders_children),
        branch_eval,
        vec![Pending::Element(element, None, Hidden::default(), Hidden::default())],
    );
    let mut out: Vec<bool> = Vec::with_capacity(heard.rows.len());
    for (at, row) in meter.each(heard.rows.iter().enumerate()) {
        let above = row.parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        let stops = at != 0 && row.roles != 0 && (row.roles & !PRESSED == 0 || row.hidden.fixed() == Some(true));
        out.push(above || stops);
        if above || stops {
            continue;
        }
        let image = at != 0 && row.roles & IMAGE != 0 && label_words_with_eval(meter, row.element, branch_eval);
        let text = row.text_hidden.as_ref().is_some_and(|hidden| hidden.fixed() != Some(true))
            && row_may_speak_with_eval(meter, row, branch_eval);
        if image || text {
            return None;
        }
    }
    let mut slots = Vec::new();
    for (parent, hidden, slot_name, fallback) in meter.each(&heard.children) {
        let above = parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        if !above && hidden.fixed() != Some(true) {
            slots.push((slot_name.clone(), *fallback));
        }
    }
    let pruned = branch_eval.is_some_and(|ev| ev.pruned_any.get());
    if slots.is_empty() && !pruned { None } else { Some(slots) }
}

/// Inspects `nodes` outside nested buttons and hidden subtrees: returns
/// `(true, [])` when own speaking text or a labeled image is present, or
/// `(false, visible_children_slots)` otherwise.
pub(crate) fn nodes_direct_name_info<'e>(
    meter: &Meter,
    nodes: &'e [ViewNode],
    renders_children: &dyn Fn(&UseDecl, Option<&str>) -> bool,
    branch_eval: Option<&BranchEval<'_>>,
) -> (bool, Vec<(Option<String>, &'e [ViewNode])>) {
    if nodes.is_empty() {
        return (false, Vec::new());
    }
    let mut pending = Vec::new();
    pushed(meter, &mut pending, nodes, None, &Hidden::default(), &Hidden::default(), Some(renders_children), branch_eval);
    let heard = walk(meter, None, Some(renders_children), branch_eval, pending);
    let mut out: Vec<bool> = Vec::with_capacity(heard.rows.len());
    for row in meter.each(&heard.rows) {
        let above = row.parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        let stops = row.roles != 0 && (row.roles & !PRESSED == 0 || row.hidden.fixed() == Some(true));
        out.push(above || stops);
        if above || stops {
            continue;
        }
        let image = row.roles & IMAGE != 0 && label_words_with_eval(meter, row.element, branch_eval);
        let text = row.text_hidden.as_ref().is_some_and(|hidden| hidden.fixed() != Some(true))
            && row_may_speak_with_eval(meter, row, branch_eval);
        if image || text {
            return (true, Vec::new());
        }
    }
    let mut slots = Vec::new();
    for (parent, hidden, slot_name, fallback) in meter.each(&heard.children) {
        let above = parent.and_then(|parent| out.get(parent).copied()).unwrap_or(false);
        if !above && hidden.fixed() != Some(true) {
            slots.push((slot_name.clone(), *fallback));
        }
    }
    (false, slots)
}

/// Each element of `nodes`, with each side of an `if`, pushed to be read
/// in their order, in the element at `parent`, under the hiding above. When
/// `renders_children` is `Some`, a slotted use/for whose receiver renders its
/// `children` descends into the passed fill so nested wrappers like
/// `ActionButton { column { Card { children } } }` contribute their accessible
/// name; otherwise a component used there pushes its use alone.
#[allow(clippy::too_many_arguments)]
fn pushed<'e>(
    meter: &Meter,
    pending: &mut Vec<Pending<'e>>,
    nodes: &'e [ViewNode],
    parent: Option<usize>,
    veil: &Hidden,
    texts: &Hidden,
    renders_children: Option<&dyn Fn(&UseDecl, Option<&str>) -> bool>,
    branch_eval: Option<&BranchEval<'_>>,
) {
    // In reverse, so the first is read first.
    for node in meter.each(nodes.iter().rev()) {
        pushed_node(meter, pending, node, parent, veil, texts, renders_children, branch_eval);
    }
}

/// One node of [`pushed`]: an element, each side of an `if` in reverse,
/// and a use, a `for`'s row's too.
#[allow(clippy::too_many_arguments)]
fn pushed_node<'e>(
    meter: &Meter,
    pending: &mut Vec<Pending<'e>>,
    node: &'e ViewNode,
    parent: Option<usize>,
    veil: &Hidden,
    texts: &Hidden,
    renders_children: Option<&dyn Fn(&UseDecl, Option<&str>) -> bool>,
    branch_eval: Option<&BranchEval<'_>>,
) {
    meter.charge(veil.ways.len().saturating_add(texts.ways.len()));
    match node {
        ViewNode::Element(element) => pending.push(Pending::Element(element, parent, veil.clone(), texts.clone())),
        ViewNode::Use(used) => {
            if let Some(renders) = renders_children {
                let mut pushed_any = false;
                for sf in meter.each(used.named_slots.iter().rev()) {
                    if !sf.nodes.is_empty() && renders(used, Some(sf.name.text.as_str())) {
                        pushed(meter, pending, &sf.nodes, parent, veil, texts, renders_children, branch_eval);
                        pushed_any = true;
                    }
                }
                if !used.children.is_empty() && renders(used, None) {
                    pushed(meter, pending, &used.children, parent, veil, texts, renders_children, branch_eval);
                    pushed_any = true;
                }
                if !pushed_any {
                    pending.push(Pending::Use(used, veil.clone(), texts.clone()));
                }
            } else {
                pending.push(Pending::Use(used, veil.clone(), texts.clone()));
            }
        }
        ViewNode::For(row) => {
            if row.inline {
                pushed(meter, pending, &row.body, parent, veil, texts, renders_children, branch_eval);
            } else if let Some(renders) = renders_children {
                let mut pushed_any = false;
                for sf in meter.each(row.row.named_slots.iter().rev()) {
                    if !sf.nodes.is_empty() && renders(&row.row, Some(sf.name.text.as_str())) {
                        pushed(meter, pending, &sf.nodes, parent, veil, texts, renders_children, branch_eval);
                        pushed_any = true;
                    }
                }
                if !row.row.children.is_empty() && renders(&row.row, None) {
                    pushed(meter, pending, &row.row.children, parent, veil, texts, renders_children, branch_eval);
                    pushed_any = true;
                }
                if !pushed_any {
                    pending.push(Pending::Use(&row.row, veil.clone(), texts.clone()));
                }
            } else {
                pending.push(Pending::Use(&row.row, veil.clone(), texts.clone()));
            }
        }
        ViewNode::If { condition, then, otherwise, .. } => {
            if let Some(ev) = branch_eval
                && let Some(val) = crate::checked::eval_slot_bool(condition, ev.lookup, Some(meter), 0)
            {
                ev.pruned_any.set(true);
                if val {
                    pushed_node(meter, pending, then, parent, veil, texts, renders_children, branch_eval);
                } else if let Some(otherwise) = otherwise {
                    pushed_node(meter, pending, otherwise, parent, veil, texts, renders_children, branch_eval);
                }
                return;
            }
            if let Some(otherwise) = otherwise {
                pushed_node(meter, pending, otherwise, parent, veil, texts, renders_children, branch_eval);
            }
            pushed_node(meter, pending, then, parent, veil, texts, renders_children, branch_eval);
        }
        ViewNode::Match { arm, cases, .. } => {
            if let Some(ev) = branch_eval {
                let reachable = crate::checked::reachable_slot_arms(arm, cases.len(), ev.lookup, Some(meter), 0);
                if reachable.pruned() {
                    ev.pruned_any.set(true);
                    for (idx, case) in meter.each(cases.iter().enumerate().rev()) {
                        if reachable.contains(idx) {
                            pushed_node(meter, pending, &case.shows, parent, veil, texts, renders_children, branch_eval);
                        }
                    }
                    return;
                }
            }
            for case in meter.each(cases.iter().rev()) {
                pushed_node(meter, pending, &case.shows, parent, veil, texts, renders_children, branch_eval);
            }
        }
        ViewNode::Children { slot, fallback, .. } => pending.push(Pending::Children(
            parent,
            veil.clone(),
            texts.clone(),
            slot.as_ref().map(|n| n.text.clone()),
            fallback.as_slice(),
        )),
    }
}

/// Each element of `pending` and each beneath it, read in order, with what
/// hides the records nearest beneath an image above (`veil`) and each text
/// beneath a button named by its label above (`texts`); and each use, its
/// host's record hidden by the veil, and by the texts' hiding when its
/// component, which `program` holds, draws no record with a role. With no
/// program a use is not read.
fn walk<'e>(
    meter: &Meter,
    program: Option<&'e Checked>,
    renders_children: Option<&dyn Fn(&UseDecl, Option<&str>) -> bool>,
    branch_eval: Option<&BranchEval<'_>>,
    mut pending: Vec<Pending<'e>>,
) -> Heard<'e> {
    let mut rows: Vec<Row<'e>> = Vec::new();
    let mut uses = Vec::new();
    let mut children = Vec::new();
    while let Some(next) = pending.pop() {
        let (element, parent, veil, texts) = match next {
            Pending::Element(element, parent, veil, texts) => (element, parent, veil, texts),
            Pending::Use(used, veil, texts) => {
                let Some(program) = program else { continue };
                let roles = program.components.get(used.component.0).is_none_or(|component| holds_roles(meter, program, &component.view, 1));
                let hidden = if roles { veil } else { veil.or(meter, texts) };
                uses.push((used, hidden));
                continue;
            }
            Pending::Children(parent, veil, texts, slot_name, fallback) => {
                children.push((parent, veil.or(meter, texts), slot_name, fallback));
                continue;
            }
        };
        meter.charge(element.attributes.len().saturating_add(1));
        let at = rows.len();
        if element.run {
            rows.push(Row { element, parent, roles: 0, input: false, video_labeled: false, label: None, hidden: Hidden::default(), text_hidden: None });
            continue;
        }
        let roles = element.record_roles();
        let own = element.label();
        let input = element.tag.text == words::INPUT;
        let has_text = element.content.is_some() || element.paragraph();
        let video_labeled = (element.tag.text == words::VIDEO || element.tag.text == crate::library::CANVAS) && own.is_some();
        let label = if roles != 0 || input || video_labeled || (element.tag.text == words::TEXT && has_text) { own } else { None };
        let (hidden, text_texts, beneath) = if input {
            // A text field's record is hidden by an image above; it holds
            // nothing.
            (veil.clone(), texts, veil)
        } else if video_labeled {
            let named = match own.map(|label| labeled(meter, label)) {
                None => Known::Is(false),
                Some(Some(words)) => Known::Is(words),
                Some(None) => Known::Reads(Atom { at, test: Test::Labeled, holds: true }),
            };
            (veil.clone().or(meter, Hidden::all(meter, &[named.not()])), texts, veil)
        } else if roles == 0 {
            (Hidden::default(), texts, veil)
        } else {
            let known = |test: Test| -> Known {
                match test {
                    Test::Role(set) if roles & !set == 0 => Known::Is(true),
                    Test::Role(set) if roles & set == 0 => Known::Is(false),
                    Test::Labeled => match own.map(|label| labeled(meter, label)) {
                        None => Known::Is(false),
                        Some(Some(words)) => Known::Is(words),
                        Some(None) => Known::Reads(Atom { at, test, holds: true }),
                    },
                    Test::Role(_) => Known::Reads(Atom { at, test, holds: true }),
                }
            };
            let (image, pressed, named) = (known(Test::Role(IMAGE)), known(Test::Role(PRESSED)), known(Test::Labeled));
            // Hidden by an image above, or by itself: an image named by
            // nothing.
            let hidden = veil.or(meter, Hidden::all(meter, &[image, named.not()]));
            // Each text beneath is hidden by a button above while no
            // button is between, and by this one while it is a button
            // named by its label.
            let texts = texts.and(meter, pressed.not()).or(meter, Hidden::all(meter, &[pressed, named]));
            (hidden, texts, Hidden::all(meter, &[image]))
        };
        // Its text's record is nearest beneath its own, or beneath the
        // image above when it has none.
        let text_hidden = has_text.then(|| beneath.clone().or(meter, text_texts.clone()));
        pushed(meter, &mut pending, &element.children, Some(at), &beneath, &text_texts, renders_children, branch_eval);
        rows.push(Row { element, parent, roles, input, video_labeled, label, hidden, text_hidden });
    }
    Heard { rows, uses, children }
}

/// Whether `label` has words, when it is written out; `None` when the
/// machine works it out.
fn labeled(meter: &Meter, label: &Expr) -> Option<bool> {
    match &written(meter, label)? {
        Value::Text(text) => Some(!text.is_empty()),
        _ => Some(true),
    }
}

/// A text's label and its words, when the machine writes its label: the
/// one value its record is read as, the label while it is not empty, else
/// the words (its own content or its paragraph's runs joined,
/// [`super::view`]). `None` for an element with a record of its own, whose
/// label names that record, and for a label written out.
pub(super) fn spoken<'e>(meter: &Meter, element: &'e ElementDecl) -> Option<(&'e Expr, Vec<&'e Expr>)> {
    let Some(Some(label)) = read(element).text else {
        return None;
    };
    if written(meter, label).is_some() {
        return None;
    }
    if let Some(content) = &element.content {
        return Some((label, vec![content.expr()]));
    }
    if element.paragraph() {
        let runs: Vec<&'e Expr> = meter
            .each(&element.children)
            .filter_map(|child| match child {
                ViewNode::Element(run) => run.content.as_ref().map(|content| content.expr()),
                _ => None,
            })
            .collect();
        return Some((label, runs));
    }
    None
}

/// The value of a label, a `disabled=` or a `checked=`, `expr`, when it is
/// written out: what the records hold. `None` when the machine works it
/// out.
pub(super) fn written(meter: &Meter, expr: &Expr) -> Option<Value> {
    look::constant(meter, expr)
}

/// Who writes `attribute` of `element`, one the look does not hold: a
/// `label=`, `role=` or `checked=`. One read as the view runs is worked out
/// as it is, and the machine writes it to the element's records, when it
/// has one that holds it: a label with no record to name writes nothing.
/// A role is the machine's when it may be more than one role, whether it
/// is read as the view runs or built from values written out.
pub(super) fn attribute<'e>(element: &'e ElementDecl, attribute: &'e AttributeDecl) -> Writer<'e> {
    let read = read(element);
    let name = attribute.name.text.as_str();
    let label = matches!(read.text, Some(Some(_))) || read.record.is_some_and(|record| record.label.is_some());
    let checked = read.record.is_some_and(|record| record.checked.is_some());
    let worked = read.record.is_some_and(|record| matches!(record.role, Role::Worked));
    match (&attribute.value, name) {
        (Shown::Bound(expr) | Shown::Fixed(expr), words::ROLE) if worked => Writer::Machine(Worked::Content(expr)),
        (Shown::Bound(expr), words::LABEL) if label => Writer::Machine(Worked::Content(expr)),
        (Shown::Bound(expr), words::CHECKED) if checked => Writer::Machine(Worked::Content(expr)),
        _ => Writer::Unmeant,
    }
}

/// The bindings `element`'s records add to those of its attributes
/// ([`attribute`]): a `disabled=` the machine works out, and a label or a
/// `checked=` a record holds that is written out but built from values (one
/// read as the view runs is a binding already).
pub(super) fn worked<'e>(meter: &Meter, element: &'e ElementDecl) -> Vec<(&'static str, &'e Expr)> {
    let read = read(element);
    let fixed = |name: &str| meter.each(&element.attributes).any(|attribute| attribute.name.text == name && matches!(attribute.value, Shown::Fixed(_)));
    let held = match (read.text, read.record) {
        (_, Some(record)) => record.label,
        (Some(label), None) => label,
        (None, None) => None,
    };
    let label = held.filter(|_| fixed(words::LABEL));
    let disabled = read.record.and_then(|record| record.disabled);
    let checked = read.record.and_then(|record| record.checked).filter(|_| fixed(words::CHECKED));
    let mut worked = Vec::new();
    for (key, expr) in [(words::LABEL, label), (words::DISABLED, disabled), (words::CHECKED, checked)] { // unmetered: three
        if let Some(expr) = expr
            && written(meter, expr).is_none()
        {
            worked.push((key, expr));
        }
    }
    worked
}

/// The bindings of what hides the records of the element at `at` of
/// `heard`, when the machine works it out ([`Hidden::fixed`]): its box's,
/// then its text's.
pub(super) fn hiding<'e>(heard: &Heard<'_>, at: usize) -> Vec<(&'e str, Worked<'e>)> {
    let Some(row) = heard.row(at) else { return Vec::new() };
    let boxed = ((row.roles != 0 || row.input || row.video_labeled) && row.hidden.fixed().is_none()).then_some((HIDDEN_KEY, Worked::Hidden { at, text: false }));
    let text = row.text_hidden.as_ref().filter(|hidden| hidden.fixed().is_none()).map(|_| (TEXT_HIDDEN_KEY, Worked::Hidden { at, text: true }));
    [boxed, text].into_iter().flatten().collect() // unmetered: two at most
}
