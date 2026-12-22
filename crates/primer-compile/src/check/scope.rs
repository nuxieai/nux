//! Where a name is written, and what is in reach there.
//!
//! A [`Cx`] is made only by [`Checker::cx`], from a [`Site`], and a site in
//! a component carries the component: no context resolves a name written
//! in a component without that component's own names. A site with no
//! component is one of its own kind ([`Site::File`], [`Site::Function`]).
//! The file a context reads is the file of what the site names, never
//! given beside it. The file its text is written in is the same, but for
//! a test written in a test file ([`Checker::written_in`]), whose lines
//! find their names in the file the rule for tests names
//! ([`Checker::test_site`]) and are refused in the test file.
//!
//! What runs later, on its own, is checked in a context of its own
//! ([`Checker::later`]): what a mutation's `then` runs, a request a
//! route row hands a prop. That context is made from the
//! site, as an action's is, so nothing of the context it is written in
//! reaches it: no values that context knows are not `none`, nothing an
//! action there receives. A `Cx` cannot be copied, so there is no other way
//! to make one.

use crate::hashed::HashMap;

use super::types::poison;
use super::{Checker, Meter};
use crate::checked::{FieldDecl, Read, Ty};
use crate::syntax::{self as syn, Span};

/// Where an expression or a type is written, which decides what it may
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Site {
    /// A declaration at the top of a file, which no component holds: a
    /// fact, a shape, a resource, a send or a function's
    /// signature. The file's names, the values of the enums it brings in,
    /// and the words of the language.
    File(usize),
    /// The body of this function: its parameters, the enums, shapes and
    /// functions of its file, and enum values: no value word.
    Function(usize),
    /// Inside this component: what an action receives, its own names, then
    /// all a file's top-level declaration reads.
    Component(usize),
    /// The steps beneath a send, by their position among the program's
    /// steps ([`super::steps`]): the send's parameters, the steps' own
    /// `let`s, then the file's names, of which they read only sends,
    /// sources, functions, shapes and enums ([`Checker::steps_reach`]).
    Steps(usize),
    /// The body of an `export operation`, by its position in
    /// [`Checker::operations`].
    Operation(usize),
}

/// What an expression is checked against: where it is, what it may read,
/// and what reading it found.
pub(super) struct Cx<'a> {
    /// The file the text checked here is written in, where a refusal of it
    /// is given.
    file: usize,
    /// The file whose names are in reach: the site's.
    names: usize,
    site: Site,
    /// The values in reach that are no member and no declaration of the
    /// file, by name: what the function or action receives, a `for`'s item
    /// and index, a `let`, and the name a `case some(v)` gives. Each is a
    /// number: a slot of [`Self::local_types`], or from [`MATCHED`] on,
    /// one of [`Self::matched`].
    pub(super) locals: HashMap<&'a str, usize>,
    /// What an action receives, as written: the names [`Self::locals`]
    /// holds, in order, for a suggestion to walk.
    pub(super) local_fields: &'a [syn::Field],
    pub(super) local_types: Vec<Ty>,
    /// What an action receives written with no type, refused for it
    /// (`parameter.type_missing`): each name reads as refused, so what
    /// reads it is not refused a second time.
    pub(super) refused: Vec<&'a str>,
    /// The names a `for` in a view gives its item and its index, when what
    /// is checked here is that `for`'s key or its row ([`Cx::with_row`]).
    pub(super) row: Option<Row<'a>>,
    /// All enclosing `for` loops in scope (outermost first), bound as
    /// consecutive `(item, index)` parameter pairs `(2*k, 2*k+1)`.
    pub(super) rows: Vec<Row<'a>>,
    /// In a row of the stack, the route it shows: the route the entry is,
    /// whose parameters `e.params` reads ([`super::router`]).
    pub(super) entry_route: Option<usize>,
    /// The paths checked here by `if valid(…)` written above in this
    /// action, at any depth, innermost last ([`Checked`]).
    pub(super) checked: Vec<Checked>,
    /// Whether anything read is something only the server works out.
    pub(super) server: bool,
    /// Whether what is checked here is inside a `derive` (top-level or
    /// component), where `env(width)` and `env(height)` are refused
    /// (`size.in_derive`).
    pub(super) in_derive: bool,
    /// Whether what is checked here runs later, on its own
    /// ([`Checker::later`]), for a refusal to say so.
    runs_later: bool,
    /// How many template parts what is checked here is written inside:
    /// text written there cannot hold a template of its own, so no edit
    /// writes one ([`Checker::expected`]).
    quoted: u32,
    /// When what is checked here is the value a tag gives a style
    /// property, worked out as the view runs: that property, for a token
    /// of the theme read in it to be refused with the author's own name
    /// for it ([`Checker::theme_color_read`]).
    pub(super) given: Option<Given>,
    /// In steps, the call a `let` holds as the whole of its value, which
    /// the steps wait for when it names a send with an answer type or a
    /// source of the server ([`Checker::awaits`]): where it names nothing
    /// in reach, a name spelled near it is weighed as that call.
    pub(super) awaited: Option<Span>,
    /// In steps that answer, the value written as their last line, where
    /// a told send is a step and not the answer ([`Checker::answer_said`]):
    /// its place, the send's name, and the type it answers.
    pub(super) answering: Option<(Span, &'a str, Ty)>,
    /// What each local a `case some(v)` of a value or a view declares
    /// reads, innermost last: local [`MATCHED`] is the first ([`Matched`]).
    matched: Vec<Matched<'a>>,
    /// Beside each of [`Self::matched`], what it hides for its case.
    hides: Vec<Hidden<'a>>,
    /// What each slot a `case some(v)` of lines declares hides for its
    /// case, innermost last ([`Self::declare_case_slot`]).
    slot_hides: Vec<Hidden<'a>>,
}

/// The number the first local a `case some(v)` of a value or a view
/// declares has among [`Cx::locals`]: past every slot, as such a local
/// holds no slot of the checker's. A read of it is a read of its id
/// ([`Matched`]). In lines the name is a slot.
pub(super) const MATCHED: usize = usize::MAX / 2;

/// What the local a `case some(v)` of a value or a view declares reads:
/// the value the `match` matched, known there not to be `none`
/// (`Checker::read_matched`).
#[derive(Debug, Clone)]
pub(super) struct Matched<'a> {
    /// The value matched, as written.
    pub(super) subject: &'a syn::Expr,
    /// Its type, with its `?` left out.
    pub(super) ty: Ty,
    /// The id a read of the local names the case by
    /// ([`crate::checked::Read::Matched`]): a read is that id alone, so no
    /// name or fact in reach where it is read changes what it reads, and
    /// the value matched is never copied into it.
    pub(super) id: usize,
    /// Whether the value matched was refused, so a read of it is too.
    pub(super) refused: bool,
    /// The fact the value matched is `some` of, when it is one: `here`,
    /// a fact or a resource the server answers. The name holds the value
    /// the fact had when it was matched, never the fact, so `since` of it
    /// is refused with the fact's own name as the fix
    /// (`Checker::since_case_name`).
    pub(super) fact: Option<Read>,
}

/// What the name a `case some(v)` gives hides for its case: the local of
/// that name, if any, and the facts rooted at the name ([`Facts`]), each
/// in reach again after the case.
#[derive(Debug, Clone)]
struct Hidden<'a> {
    name: &'a str,
    local: Option<usize>,
    facts: Facts,
}

/// The facts known in reach of the paths rooted at one name, the name or
/// a field of it at any depth: those checked, each with its place among
/// [`Cx::checked`].
#[derive(Debug, Clone, Default)]
pub(super) struct Facts {
    checked: Vec<(usize, Checked)>,
}

/// Whether the path `key` is rooted at `name`: is the name, or a field of
/// it at any depth.
fn rooted(key: &str, name: &str) -> bool {
    key.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(crate::words::DOT))
}

/// The value a tag gives a style property, worked out as the view runs
/// ([`Cx::given`]).
#[derive(Debug, Clone)]
pub(super) struct Given {
    /// The property, as written: `color`, `background-color`.
    pub(super) property: String,
}

/// A path the lines beneath `if valid(E)` hold checked, `E` as written
/// ([`super::expr::path_key`]), and the line beneath it that set the value
/// since, if one did, with the name that line sets: from that line on the
/// check no longer holds for a `submit` of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checked {
    pub(super) path: String,
    pub(super) set: Option<(Span, Span)>,
}

/// The names a `for` in a view gives what each row reads: its item, and
/// its index when it is written. They are the first two of
/// [`Cx::locals`], read as parameters 0 and 1, as what an action receives
/// is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Row<'a> {
    pub(super) item: &'a str,
    pub(super) index: Option<&'a str>,
}

/// How many values a `for` hands each row: its item and its index.
const ROW_VALUES: usize = 2;

impl<'a> Cx<'a> {
    /// The file the text checked here is written in, where a refusal of
    /// it is given and whose text an edit is judged by: the site's, but
    /// for a test in a test file.
    pub(super) fn file(&self) -> usize {
        self.file
    }

    /// The file whose names are in reach: the site's.
    pub(super) fn names(&self) -> usize {
        self.names
    }

    /// Whether the text checked here is written in another file than the
    /// one whose names are in reach, so that no `use` line of the file it
    /// is written in brings a name in.
    pub(super) fn written_elsewhere(&self) -> bool {
        self.file != self.names
    }

    pub(super) fn site(&self) -> Site {
        self.site
    }

    /// Whether what is checked here runs later, on its own.
    pub(super) fn runs_later(&self) -> bool {
        self.runs_later
    }

    /// Whether what is checked here is written inside a template's part.
    pub(super) fn quoted(&self) -> bool {
        self.quoted > 0
    }

    /// What is checked next is written inside a template's part, until
    /// [`Self::unquote`].
    pub(super) fn quote(&mut self) {
        self.quoted = self.quoted.saturating_add(1);
    }

    pub(super) fn unquote(&mut self) {
        self.quoted = self.quoted.saturating_sub(1);
    }

    /// Declares the local `name` a `case some(v)` of a value or a view
    /// gives, reading `matched`, until [`Self::leave_matched`]. It hides
    /// for its case whatever else has the name, and the facts rooted at
    /// the name: they are of what it hides.
    pub(super) fn declare_matched(&mut self, name: &'a str, matched: Matched<'a>) {
        let local = self.locals.insert(name, MATCHED.saturating_add(self.matched.len()));
        let facts = self.swap_facts(name, Facts::default());
        self.matched.push(matched);
        self.hides.push(Hidden { name, local, facts });
    }

    /// Takes the local [`Self::declare_matched`] declared last out of
    /// reach, and what it hid back into reach.
    pub(super) fn leave_matched(&mut self) {
        self.matched.pop();
        if let Some(hidden) = self.hides.pop() {
            self.bring_back(hidden);
        }
    }

    /// Declares the name a `case some(v)` of lines gives as a slot of type
    /// `ty`, as a `let` of the value matched at the top of the case would
    /// be, until [`Self::leave_case_slot`]: its number among
    /// [`Self::locals`]. It hides for its case whatever else has the name,
    /// and the facts rooted at the name.
    pub(super) fn declare_case_slot(&mut self, name: &'a str, ty: Ty) -> usize {
        let index = self.local_types.len();
        self.local_types.push(ty);
        let local = self.locals.insert(name, index);
        let facts = self.swap_facts(name, Facts::default());
        self.slot_hides.push(Hidden { name, local, facts });
        index
    }

    /// Takes the slot [`Self::declare_case_slot`] declared last out of
    /// reach, and what it hid back into reach.
    pub(super) fn leave_case_slot(&mut self) {
        if let Some(hidden) = self.slot_hides.pop() {
            self.bring_back(hidden);
        }
    }

    fn bring_back(&mut self, hidden: Hidden<'a>) {
        let Hidden { name, local, facts } = hidden;
        self.swap_facts(name, facts);
        self.put_back(name, local);
    }

    fn put_back(&mut self, name: &'a str, local: Option<usize>) {
        match local {
            Some(local) => self.locals.insert(name, local),
            None => self.locals.remove(name),
        };
    }

    /// Takes every fact rooted at `name` out of reach, and puts `facts` in
    /// reach in their place: what was taken.
    fn swap_facts(&mut self, name: &str, facts: Facts) -> Facts {
        let mut taken = Facts::default();
        for index in (0..self.checked.len()).rev() { // unmetered: the paths checked in reach, one for each `if valid(…)` above
            if self.checked.get(index).is_some_and(|checked| rooted(&checked.path, name)) {
                taken.checked.push((index, self.checked.remove(index)));
            }
        }
        taken.checked.reverse();
        for (index, checked) in facts.checked { // unmetered: the paths taken out of reach before
            self.checked.insert(index.min(self.checked.len()), checked);
        }
        taken
    }

    /// Every local in reach that holds a slot, hidden for a case or not,
    /// by its number: a local a `case some(v)` of a value or a view
    /// declares holds none.
    pub(super) fn slots(&self) -> Vec<usize> {
        let hidden = self.hides.iter().chain(&self.slot_hides).filter_map(|hidden| hidden.local); // unmetered: one for each case this is inside
        let locals = self.locals.clone().into_sorted_by(|one, other| one.1.cmp(&other.1).then(one.0.cmp(other.0))).into_iter().map(|(_, local)| local); // unmetered: charged by the caller, one for each local
        let mut slots: Vec<usize> = locals.chain(hidden).filter(|local| self.matched(*local).is_none()).collect(); // unmetered: charged by the caller, one for each local
        slots.sort_unstable(); // unmetered: charged by the caller
        slots.dedup();
        slots
    }

    /// What the local numbered `local` reads, when a `case some(v)`
    /// declared it.
    pub(super) fn matched(&self, local: usize) -> Option<&Matched<'a>> {
        self.matched.get(local.checked_sub(MATCHED)?)
    }

    /// The type of the local numbered `local`.
    pub(super) fn local_type(&self, local: usize) -> Option<&Ty> {
        match self.matched(local) {
            Some(matched) => Some(&matched.ty),
            None => self.local_types.get(local),
        }
    }

    /// The component written in, when there is one.
    pub(super) fn component(&self) -> Option<usize> {
        match self.site {
            Site::Component(component) => Some(component),
            Site::File(_) | Site::Function(_) | Site::Steps(_) | Site::Operation(_) => None,
        }
    }

    /// How many of [`Self::locals`] are received, read as parameters: what
    /// an action receives, or a `for`'s item and index. An action's `let`s
    /// follow them.
    pub(super) fn received(&self) -> usize {
        if !self.rows.is_empty() {
            self.local_types.len()
        } else if self.row.is_some() {
            ROW_VALUES
        } else {
            self.local_fields.len()
        }
    }

    /// Binds the item of a `for` in a view, of type `item`, as parameter 0,
    /// and its index, a `number`, as parameter 1, by the names `row` gives
    /// them.
    pub(super) fn with_row(mut self, row: Row<'a>, item: Ty) -> Self {
        self.locals.insert(row.item, 0);
        if let Some(index) = row.index {
            self.locals.entry(index).or_insert(1);
        }
        self.local_types = vec![item, Ty::Number]; // unmetered: two
        self.row = Some(row);
        self.rows = vec![row]; // unmetered: one
        self
    }

    /// Binds all enclosing `for` loops in a view (outermost first) as
    /// consecutive `(item, index)` parameter pairs `(2*k, 2*k+1)`.
    pub(super) fn with_rows(mut self, rows: &[(Row<'a>, Ty)]) -> Self {
        self.local_types.clear();
        self.rows.clear();
        for (k, (row, item)) in rows.iter().enumerate() { // unmetered: one for each enclosing `for`, bounded by `MAX_LEVELS`
            let base = k.saturating_mul(ROW_VALUES);
            self.locals.insert(row.item, base);
            if let Some(index) = row.index {
                if index != row.item {
                    self.locals.insert(index, base.saturating_add(1));
                }
            }
            self.local_types.push(item.clone());
            self.local_types.push(Ty::Number);
            self.rows.push(*row);
            self.row = Some(*row);
        }
        self
    }

    /// Binds what an action receives, by name: each of `fields` with its
    /// type among `types`, which hold them in the order written, beside
    /// any of `untyped`, written with no type and refused for it.
    pub(super) fn with_locals(mut self, meter: &Meter, fields: &'a [syn::Field], untyped: &'a [syn::Parameter], types: &[FieldDecl]) -> Self {
        for (index, field) in meter.each(fields.iter().enumerate()) {
            self.locals.entry(field.name.text.as_str()).or_insert(index);
        }
        // Both are in the order written, so one walk pairs them.
        let mut types = types.iter().peekable(); // unmetered: walked below, charged with `fields`
        self.local_types = meter
            .each(fields.iter())
            .map(|field| {
                // unmetered: each of `types` is passed once over the whole walk, charged with `fields`
                while types.next_if(|ty| ty.span.start < field.span.start).is_some() {}
                types.next_if(|ty| ty.span == field.span).map_or_else(poison, |ty| ty.ty.clone())
            })
            .collect();
        self.refused = meter.each(untyped.iter()).map(|parameter| parameter.name.text.as_str()).collect();
        self.local_fields = fields;
        self
    }
}

impl<'a> Checker<'a> {
    /// The context of `site`: with [`Self::later`] and
    /// [`Self::written_in`], the only ways a [`Cx`] is made.
    pub(super) fn cx(&self, site: Site) -> Cx<'a> {
        let file = self.site_file(site);
        let mut cx = Cx {
            file,
            names: file,
            site,
            locals: HashMap::new(),
            local_fields: &[],
            local_types: Vec::new(),
            refused: Vec::new(),
            row: None,
            rows: Vec::new(),
            entry_route: None,
            checked: Vec::new(),
            server: false,
            in_derive: false,
            runs_later: false,
            quoted: 0,
            given: None,
            awaited: None,
            answering: None,
            matched: Vec::new(),
            hides: Vec::new(),
            slot_hides: Vec::new(),
        };
        // The locals the `case some(v)`s of the view `match`es this is
        // inside declare.
        for (name, matched) in self.view_matched.iter() { // unmetered: one for each view `match` this is inside, held to how deep a view goes
            cx.declare_matched(*name, matched.clone());
        }
        if matches!(site, Site::Component(_)) && !self.view_rows.is_empty() {
            cx = cx.with_rows(&self.view_rows);
        }
        cx
    }

    /// The context of something written at `site` that runs later, as the
    /// body of its own action: what a mutation's `then` runs, a request
    /// a route row hands a prop. It reads the
    /// component's own members and what the file has in reach, and
    /// nothing of the context it is written in.
    pub(super) fn later(&self, site: Site) -> Cx<'a> {
        Cx { runs_later: true, ..self.cx(site) }
    }

    /// The context of `site` for a line written in the file `file`: a
    /// test's step, which finds its names at `site` and is refused where
    /// it is written. For a test written where its names are, it is
    /// [`Self::cx`].
    pub(super) fn written_in(&self, site: Site, file: usize) -> Cx<'a> {
        Cx { file, ..self.cx(site) }
    }

    /// The file a remedy tells the author to write in, beside a line read
    /// at `cx`: "this file" for a line written where its names are found,
    /// and that file by its path (`` `main.pr` ``) for a line of a test
    /// file, which holds only tests and the lines that set what they start
    /// with. The one place a remedy's "this file"
    /// is said, so none asks for a line in a test file.
    pub(super) fn names_file(&self, cx: &Cx<'a>) -> String {
        if !cx.written_elsewhere() {
            return "this file".to_string();
        }
        let path = self.files.get(cx.names()).map_or("", |info| info.path);
        // The path, copied once into what the remedy says.
        self.meter.charge(path.len());
        format!("`{path}{}`", crate::words::SOURCE_EXTENSION)
    }

    /// The component a remedy tells the author to declare a member in,
    /// beside a line read at `cx`: "this component", or "the root" for a
    /// line of a test file, whose steps find the root's names.
    pub(super) fn names_component(&self, cx: &Cx<'a>) -> &'static str {
        if cx.written_elsewhere() { "the root" } else { "this component" }
    }

    /// The file of what `site` names: where its names are looked up and
    /// where a refusal there is given.
    pub(super) fn site_file(&self, site: Site) -> usize {
        let file = match site {
            Site::File(file) => Some(file),
            Site::Function(function) => self.functions.get(function).map(|info| info.file),
            Site::Component(component) => self.components.get(component).map(|info| info.file),
            Site::Steps(steps) => self.bodies.get(steps).map(|body| body.file),
            Site::Operation(op) => self.operations.get(op).map(|info| info.file),
        };
        file.unwrap_or_default()
    }
}
