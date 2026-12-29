//! The router of a `routes` table: the table at the top of the root's
//! file, the functions that read and change its stack, and the root's
//! view, which lists the stack and says how each route shows.
//!
//! A program is a table program when its root's file has a `routes` table
//! at its left edge ([`Checker::find_table`]). The table declares a state
//! of the root, the router, which starts with nothing showing. A router is
//! a value of the type `Router`: `top` and `depth` read one, and `push`,
//! `back`, `replace`, `go`, `open` and `empty` give one changed. It may be a prop,
//! a value an action receives, a `let`, a `derive` or a component's state,
//! and it is not compared, joined into a text, held in a list or a shape,
//! saved or sent (`router.value`). The root's router is the one that shows:
//! it is written only in an action of the root, from a router.
//! `stack(nav)` is read only as the list of the one `for` of the root's
//! view, written straight under `view` with nothing around it
//! ([`Checker::stack_view`]); each row beneath it is one use of a
//! component, with how it is presented.
//!
//! An entry of the stack is a value of the type `Entry`, read by its
//! `id`, `name` and `params`; it is not compared with another
//! (`entry.compared`), and not joined into a text, saved or sent
//! (`entry.value`).

use crate::hashed::{HashMap, HashSet};

use super::expected::{Expected, Plain, Want};
use super::expr::{Found, NoWord, NotMember, Space};
use super::flow::ActionWork;
use super::near::Said;
use super::scope::Row;
use super::types::is_poison;
use super::view::{Named, for_word};
use super::{Checker, Cx, Item, Member, Prepared, Site, Source, UnsavedRead};
use crate::checked::{
    self as out, Change, ComponentId, Detent, EntryField, Expr, ExprKind, Fill, Presentation, Press, Request, RouterCall, RouterDecl, StackRouteDecl, Step,
    SwipeDecl, Ty, ViewNode,
};
use crate::refusals::{self as ids, Kind, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words;
use primer_plan::Instr;
use primer_plan::limits::{MAX_DETENTS, MAX_ROUTE_PARAMS};

/// What the body an action of the root is written as holds of the root's
/// router ([`Checker::handing`]), for the one rule of whether it stores a
/// router it was handed ([`Handing::presents`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Handing {
    /// It writes the root's router.
    pub(super) stores: bool,
    /// It reads a `derive` of the type `Router`, or a state of that type
    /// other than the root's router.
    pub(super) kept: bool,
    /// It reads a value of the type `Router` that the action receives.
    pub(super) received: bool,
}

impl Handing {
    /// Whether the body stores a router it was handed in the root's router,
    /// which may show a component that was not showing, so the action
    /// needs the person's phone: it writes the root's router, and
    /// anywhere in it reads a router the action receives, a `derive` of
    /// the router's type, or a state of that type other than the router.
    /// This is the plan's `stores_handed` (`primer-plan`, `load_router.rs`)
    /// said over the checked tree: it stores the router's slot and reads a
    /// parameter, a derive or another slot of the router's type. A write
    /// of the router from anything else is the router with entries taken
    /// away, or a change that may show one (`push`, `replace`, `go`, `open`),
    /// which [`Checker::grows_router`] counts wherever it stands, as the
    /// plan does. The one place the checker decides it.
    pub(super) fn presents(self) -> bool {
        self.stores && (self.kept || self.received)
    }

    /// What a line that runs this action writes into the body it stands
    /// in: all of it but what the action receives, which there is a local
    /// holding the line's argument.
    pub(super) fn in_place(self) -> Self {
        Self { received: false, ..self }
    }

    /// Both bodies' marks, as one body.
    pub(super) fn with(self, other: Self) -> Self {
        Self { stores: self.stores || other.stores, kept: self.kept || other.kept, received: self.received || other.received }
    }
}

/// The program's one `routes` table, once found.
pub(super) struct Table<'a> {
    /// The file it is written in: the root's.
    pub(super) file: usize,
    pub(super) syntax: &'a syn::RouteTable,
    /// Its routes, each name once, in the order written.
    pub(super) routes: Vec<TableRoute<'a>>,
    pub(super) by_name: HashMap<&'a str, usize>,
    /// The root state that holds the router, by position, once declared.
    pub(super) state: Option<usize>,
    /// The root's view, which lists the stack.
    pub(super) view: Option<&'a [syn::Node]>,
    /// What each route's row shows, once the root's view is checked.
    pub(super) rows: Vec<Option<RowShown>>,
    /// The route named `notfound`, by position, when its path takes no
    /// parameter ([`Checker::find_table`]).
    pub(super) notfound: Option<usize>,
}

/// One route of the table.
pub(super) struct TableRoute<'a> {
    pub(super) row: &'a syn::TableRow,
    /// Its parameters' names, in the order its path writes them.
    pub(super) params: Vec<&'a str>,
    /// The route its row is nested under, by position among the routes:
    /// always an earlier one ([`Checker::find_table`]).
    pub(super) parent: Option<usize>,
    /// For each of the parent's parameters, the position of its name among
    /// this route's ([`out::StackRouteDecl::parent_fills`]).
    pub(super) parent_fills: Vec<u8>,
}

/// What a route's row of the stack shows, and how.
#[derive(Debug, Clone)]
pub(super) struct RowShown {
    pub(super) component: usize,
    pub(super) presentation: Presentation,
    /// Where the value of `presentation=` is written, when it is.
    pub(super) presentation_at: Option<Span>,
    pub(super) detents: Vec<Detent>,
    pub(super) swipe: SwipeDecl,
    /// Where the value of `swipe=` is written, when it names a control.
    pub(super) swipe_at: Option<Span>,
    /// Optional 0-arg root action run when a `presentation="custom"` or `presentation="fade"` route finishes landing.
    pub(super) presentationend: Option<usize>,
    /// Optional explicit enter/exit timing for `presentation="custom"` or `presentation="fade"`.
    pub(super) timing: Option<primer_plan::PresentationTiming>,
    pub(super) fills: Vec<Fill>,
}

/// One attribute written on a use: its name, its value and its whole.
pub(super) type Written3<'a> = (&'a syn::Name, &'a syn::Expr, Span);

/// The words a row of the stack says how it is presented with, as a use
/// in the root's view gathers them ([`Checker::use_of`]).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RowWords<'a> {
    pub(super) presentation: Option<Written3<'a>>,
    pub(super) detent: Option<Written3<'a>>,
    pub(super) swipe: Option<Written3<'a>>,
    pub(super) presentation_timing: Option<Written3<'a>>,
    pub(super) presentationend: Option<Written3<'a>>,
}

/// The words of a row of the stack, which no other place takes.
pub(super) const ROW_WORDS: &[&str] = &[
    words::PRESENTATION,
    words::DETENT,
    words::SWIPE,
    words::PRESENTATION_TIMING,
    words::PRESENTATIONEND,
];

/// The functions of the router: the one list of them, which a call's
/// suggestions read too ([`Checker::names_in_reach`]).
pub(super) const ROUTER_FUNCTIONS: &[&str] =
    &[words::PATH, words::PUSH, words::BACK, words::REPLACE, words::GO, words::ROUTER_OPEN, words::EMPTY, words::TOP, words::DEPTH, words::STACK, words::QUERY];

/// What a place handed to a change is written as, when it is not
/// `path(…)` (`router.location`).
enum Location {
    /// Text that is a route's path.
    Text(String),
    /// A route's name, unquoted.
    Name(String),
    Other,
}

/// The parameters a path names: each segment that starts with `:`.
fn path_params(path: &str) -> Vec<&str> {
    path.split('/').filter_map(|segment| segment.strip_prefix(':')).collect() // unmetered: a path, which the reader bounds
}

/// The name of a component made from a route's: `paywall_sheet` is
/// `PaywallSheet`.
fn camel(name: &str) -> String {
    let mut out = String::new();
    for part in name.split('_') { // unmetered: a name, which the reader bounds
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// The last part of a path: `main.pr` of `app/main.pr`.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The field of the entry `item`, other than `name`, that `condition`
/// compares with a text: `e.nme == "paywall"`.
fn other_field<'a>(condition: &'a syn::Expr, item: &str) -> Option<&'a syn::Name> {
    let syn::ExprKind::Binary { operator: syn::Operator::Equal, left, right } = &condition.kind else { return None };
    let field = |name: &'a syn::Expr, text: &'a syn::Expr| match (&name.kind, &text.kind) {
        (syn::ExprKind::Field { of, name, optional: false }, syn::ExprKind::Text(_))
            if name.text != words::ENTRY_NAME && matches!(&of.kind, syn::ExprKind::Name(of) if of == item) =>
        {
            Some(name)
        }
        _ => None,
    };
    field(left, right).or_else(|| field(right, left))
}

/// Where the words of a text written at `at` stand, inside its quotes,
/// when it is written on one line with nothing escaped; `at` otherwise.
fn quoted(at: Span, words: &str) -> Span {
    let inside = at.end.column.checked_sub(at.start.column).and_then(|width| width.checked_sub(2));
    if at.start.line != at.end.line || inside != u32::try_from(words.chars().count()).ok() { // unmetered: the letters of one name, read once
        return at;
    }
    Span::new(syn::Pos::new(at.start.line, at.start.column + 1), syn::Pos::new(at.end.line, at.end.column - 1))
}

/// Whether `expr` is `<item>.<field>`.
fn item_field(expr: &syn::Expr, item: &str, field: &str) -> bool {
    match &expr.kind {
        syn::ExprKind::Field { of, name, optional: false } => name.text == field && matches!(&of.kind, syn::ExprKind::Name(of) if of == item),
        _ => false,
    }
}

/// Whether `expr` is `<name>`, the router written alone.
fn is_name(expr: &syn::Expr, name: &str) -> bool {
    matches!(&expr.kind, syn::ExprKind::Name(written) if written == name)
}

/// Whether `params`, an entry's `params` read in `cx`, is the `params` of
/// the entry of the row being checked: the item of the stack's `for`,
/// which a row reads as parameter 0 ([`Cx::with_row`]).
pub(super) fn row_entry(cx: &Cx<'_>, params: &Expr) -> bool {
    cx.row.is_some()
        && matches!(
            &params.kind,
            ExprKind::Field { of, field: out::Field::Entry(EntryField::Params), .. } if matches!(of.kind, ExprKind::Read(out::Read::Parameter(0)))
        )
}

/// Whether a value of type `ty` holds an entry of the stack, or the
/// `params` of one, inside an optional, a list or a map however deep,
/// not counting a shape ([`Checker::holds_entry`] counts one).
pub(super) fn holds_entry(ty: &Ty) -> bool {
    match ty {
        Ty::Entry | Ty::Params => true,
        Ty::Optional(inner) | Ty::List(inner) => holds_entry(inner),
        Ty::Map { value, .. } => holds_entry(value),
        _ => false,
    }
}

/// Whether a value of type `ty` holds a router, itself or inside an
/// optional, a list or a map however deep.
pub(super) fn holds_router(ty: &Ty) -> bool {
    match ty {
        Ty::Router => true,
        Ty::Optional(inner) | Ty::List(inner) => holds_router(inner),
        Ty::Map { value, .. } => holds_router(value),
        _ => false,
    }
}

/// Whether a value of type `ty` holds a router inside an optional, a list
/// or a map: a router is handed by itself.
pub(super) fn router_held(ty: &Ty) -> bool {
    match ty {
        Ty::Optional(inner) | Ty::List(inner) => holds_router(inner),
        Ty::Map { value, .. } => holds_router(value),
        _ => false,
    }
}

/// Why a router or an entry is refused where it stands, which says the
/// fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handed {
    /// Compared, or joined into a text.
    Compared,
    /// In a list, an optional, a map or a shape.
    Held,
    /// Given `persist`.
    Persist,
    /// Handed to a send, a source, a resource or a function.
    Host,
    /// Given by what never gives one ([`super::expr::origin`]). A host's
    /// value never holds an entry: its type is refused where it is written.
    Taken,
}

/// Whether `list` is `stack(…)`.
pub(super) fn is_stack(list: &syn::Expr) -> bool {
    matches!(&list.kind, syn::ExprKind::Call { name, .. } if name.text == words::STACK)
}

/// Where a line of a view is written.
fn node_span(node: &syn::Node) -> Span {
    match node {
        syn::Node::Element(element) => element.span,
        syn::Node::If { span, .. } | syn::Node::IfCase { span, .. } | syn::Node::For { span, .. } | syn::Node::Match { span, .. } => *span,
    }
}

/// Whether a line of a view holds a `for` over `stack(…)`, beneath it.
/// Gives the `for`'s line, the tag of the element holding it straight,
/// when an element does, and the name the `for` gives each entry.
fn holds_stack<'n>(nodes: &'n [syn::Node], holder: Option<&'n str>) -> Option<(Span, Option<&'n str>, &'n str)> {
    for node in nodes { // unmetered: the view, which the reader bounds
        let found = match node {
            syn::Node::For { span, item, list, .. } if is_stack(list) => Some((*span, holder, item.text.as_str())),
            syn::Node::For { .. } => None,
            syn::Node::Element(element) => holds_stack(&element.children, Some(element.tag.text.as_str())),
            syn::Node::Match { cases, .. } => cases.iter().find_map(|case| holds_stack(&case.nodes, None)),
            syn::Node::If { then, otherwise, .. } | syn::Node::IfCase { then, otherwise, .. } => {
                holds_stack(then, None).or_else(|| otherwise.as_ref().and_then(|otherwise| holds_stack(&otherwise.nodes, None)))
            }
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// A detent written as one word: `medium`, `large`, `fit-content`, a
/// number of points, or a percent.
fn detent_word(word: &str) -> Option<Detent> {
    match word {
        words::MEDIUM => Some(Detent::Medium),
        words::LARGE => Some(Detent::Large),
        words::FIT_CONTENT => Some(Detent::FitContent),
        _ => {
            if let Some(percent) = word.strip_suffix('%') {
                let value: f64 = percent.parse().ok()?;
                return (value > 0.0 && value <= 100.0).then_some(Detent::Percent(value));
            }
            let value: f64 = word.parse().ok()?;
            (value.is_finite() && value > 0.0).then_some(Detent::Points(value))
        }
    }
}

impl<'a> Checker<'a> {
    /// The router's name, in a table program.
    pub(super) fn router_name(&self) -> Option<&'a str> {
        self.table.as_ref().map(|table| table.syntax.name.text.as_str())
    }

    /// Whether `state`, of `component`, is the router.
    pub(super) fn is_router_state(&self, component: usize, state: usize) -> bool {
        component == self.root && self.table.as_ref().is_some_and(|table| table.state == Some(state))
    }

    /// Whether `router`, written at `cx`, names the router: the root's
    /// state, in reach there.
    fn router_in_reach(&self, cx: &Cx<'a>, router: &str) -> bool {
        matches!(
            self.find(cx, router, Space::Value),
            Found::Member(Member::State(state)) if cx.component().is_some_and(|component| self.is_router_state(component, state))
        )
    }

    /// Whether `expr`, written at `cx`, is the router: a name alone that
    /// resolves there to the root's router state. A parameter, a `for`'s
    /// item, a local, a prop or anything else of the router's name that
    /// is in reach there is not the router, whatever it is called.
    pub(super) fn is_router(&self, cx: &Cx<'a>, expr: &syn::Expr) -> bool {
        self.router_name().is_some_and(|router| is_name(expr, router) && self.router_in_reach(cx, router))
    }

    /// Whether `expr`, written at `cx`, is the router's name where it names
    /// nothing: out of the reach of the root's state, where it can only
    /// have been meant as the router.
    fn router_out_of_reach(&self, cx: &Cx<'a>, expr: &syn::Expr) -> bool {
        self.router_name()
            .is_some_and(|router| is_name(expr, router) && matches!(self.find(cx, router, Space::Value), Found::Nothing))
    }

    /// The table's routes, for a message: "`paywall`, `done`".
    fn routes_named(&self) -> String {
        let names: Vec<String> = self
            .table
            .as_ref()
            .map(|table| self.meter.each(table.routes.iter()).map(|route| format!("`{}`", route.row.name.text)).collect())
            .unwrap_or_default();
        names.join(", ")
    }

    /// `stack.twice`'s fix: keep the first `for` over the stack, whose
    /// entries are named `item`, and give it a line for each route, the
    /// first route of the table written out. The Kind's own fix with no
    /// route.
    fn stack_twice_fix(&self, item: &str) -> Remedy {
        match self.first_route() {
            "" => ids::STACK_TWICE.remedy(),
            route => Remedy::written(
                Written::StackTwice,
                format!("Remove this `{}`, and give the first one an `{}` line for each route, naming that route.", words::FOR, page_line(item, route)),
            ),
        }
    }

    /// The first route's name, for an example.
    fn first_route(&self) -> &'a str {
        self.table.as_ref().and_then(|table| table.routes.first()).map_or("", |route| route.row.name.text.as_str())
    }

    /// Whether a line the reader refused may have been part of the
    /// `routes` table: one inside it, one of the root's file that writes
    /// `routes` at any depth, or a line of the root's file in no
    /// declaration that is indented, as a row is.
    /// What is concluded about the table's routes says nothing then.
    pub(super) fn table_unsure(&self) -> bool {
        self.components.get(self.root).is_some_and(|root| self.table_unsure_in(root.file))
    }

    /// [`Self::table_unsure`], with the root's file named: while the root
    /// is declared, before it is among the components. Walks the file's
    /// refused lines, and its declarations for each, only when the reader
    /// refused something.
    pub(super) fn table_unsure_in(&self, root_file: usize) -> bool {
        let Some(info) = self.files.get(root_file) else { return false };
        if info.refused.is_empty() {
            return false;
        }
        if let Some(table) = self.table.as_ref()
            && self.incomplete(table.file, table.syntax.span)
        {
            return true;
        }
        let table_like = |line: &Span| {
            let at = info.lines.get((line.start.line as usize).saturating_sub(1)).copied();
            at.and_then(|at| info.text.get(at..)).is_some_and(|rest| rest.starts_with(' ') || rest.starts_with(words::ROUTES))
        };
        // A refused line that writes `routes` may be the table, wherever
        // it stands.
        let table_word = |line: &Span| {
            let at = info.lines.get((line.start.line as usize).saturating_sub(1)).copied();
            at.and_then(|at| info.text.get(at..)).is_some_and(|rest| rest.trim_start_matches(' ').starts_with(words::ROUTES))
        };
        self.meter.each(info.refused.iter()).filter(|line| table_like(line)).any(|line| {
            table_word(line)
                || !self.meter.each(&info.syntax.declarations).any(|declaration| {
                    let span = declaration.span();
                    span.start <= line.start && line.start <= span.end
                })
        })
    }

    /// A refusal whose message is its rule.
    pub(super) fn ruled(&mut self, file: usize, at: Span, kind: Kind, fix: Remedy) {
        self.refuse(file, at, kind, kind.rule.to_string(), fix);
    }

    /// Finds the program's `routes` table: the first written at the left
    /// edge of the root's file, or else the first written inside the root,
    /// which [`Self::declare_component`] refuses where it is. Each other is
    /// refused where it is written (`routes.place`). Its rows are checked:
    /// each name once, each parameter of a path once, at most
    /// [`MAX_ROUTE_PARAMS`] of them, and a nested row's path holding every
    /// parameter of the row it is nested under (`routes.parent_parameter`).
    /// The one place a route's parent and what fills the page beneath are
    /// decided, from the row the reader read it beneath.
    pub(super) fn find_table(&mut self, sources: &'a [Source], root_file: usize) {
        let root_component = sources.get(root_file).and_then(|source| {
            source.file.declarations.iter().find_map(|declaration| match declaration { // unmetered: stops at the first component
                syn::Declaration::Component(component) => Some(component),
                _ => None,
            })
        });
        let root_path = sources.get(root_file).map_or("", |source| source.path.as_str());
        let mut first: Option<&'a syn::RouteTable> = None;
        for (file, source) in self.meter.each(sources.iter().enumerate()) {
            if source.external {
                continue;
            }
            for table in self.meter.each(&source.file.tables) {
                if file == root_file && first.is_none() {
                    first = Some(table);
                    continue;
                }
                let at = Span::new(table.span.start, table.name.span.end);
                let fix = match first.filter(|_| file == root_file) {
                    Some(first) => Remedy::written(
                        Written::RoutesPlaceSecond,
                        format!("Add these rows to the first table, `{} {}`, and remove this one.", words::ROUTES, first.name.text),
                    ),
                    None => Remedy::written(
                        Written::RoutesPlaceFile,
                        format!("Move it to the root's file, `{}`. A component is handed the actions that push, as props.", file_name(root_path)),
                    ),
                };
                self.ruled(file, at, ids::ROUTES_PLACE, fix);
            }
        }
        let table = first.or_else(|| {
            root_component.and_then(|component| {
                component.members.iter().find_map(|member| match member { // unmetered: stops at the first table
                    syn::Member::Table(table) => Some(table),
                    _ => None,
                })
            })
        });
        let Some(table) = table else { return };
        let file = root_file;
        let mut routes: Vec<TableRoute<'a>> = Vec::new();
        let mut by_name: HashMap<&'a str, usize> = HashMap::new();
        // The route each row is, by the row's position: none for a row
        // whose name an earlier row has.
        let mut route_of: Vec<Option<usize>> = Vec::new();
        let mut notfound = None;
        for row in self.meter.each(&table.rows) {
            self.meter.charge(row.path.text.len());
            let params = path_params(&row.path.text);
            let mut seen: HashMap<&str, ()> = HashMap::new();
            for param in self.meter.each(&params) {
                if seen.insert(param, ()).is_some() {
                    self.ruled(file, row.path.span, ids::NAME_DECLARED_TWICE, ids::NAME_DECLARED_TWICE.remedy());
                    break;
                }
            }
            if params.len() > MAX_ROUTE_PARAMS as usize {
                self.ruled(file, row.path.span, ids::LIMIT_PLAN, ids::LIMIT_PLAN.remedy());
            }
            let name = row.name.text.as_str();
            if let Some(&earlier) = by_name.get(name) {
                let first = routes.get(earlier).map(|route| route.row.name.span);
                self.declared_twice(file, &row.name, ids::NAME_DECLARED_TWICE.rule.to_string(), first, ids::NAME_DECLARED_TWICE.remedy());
                route_of.push(None);
                continue;
            }
            // A row beneath one declared twice is nested under none: that
            // name is refused already.
            let parent = row.parent.and_then(|above| route_of.get(above).copied().flatten());
            // A row under one whose path holds too many parameters is
            // filled from none of them: that path is refused already, and
            // what is copied here is never more than the limit.
            let parent_fills = match parent.and_then(|parent| routes.get(parent)).filter(|above| above.params.len() <= MAX_ROUTE_PARAMS as usize) {
                Some(above) => {
                    if row.surface != above.row.surface {
                        let at = row.surface_at.unwrap_or(row.span);
                        let message = format!(
                            "nested route `{}` has surface `\"{}\"`, while its parent `{}` has surface `\"{}\"`",
                            row.name.text,
                            row.surface.name(),
                            above.row.name.text,
                            above.row.surface.name()
                        );
                        let mut raised = Raised::new(file, at, ids::ROUTE_SURFACE_NESTED, message, ids::ROUTE_SURFACE_NESTED.remedy());
                        raised.also.push(Seen {
                            file,
                            at: above.row.span,
                            note: format!("parent route `{}` is declared here", above.row.name.text),
                        });
                        self.raise(raised);
                    }
                    let above = above.params.clone(); // unmetered: at most MAX_ROUTE_PARAMS
                    self.parent_fills(file, row, &params, &above)
                }
                None => Vec::new(),
            };
            // The row an address no route matches goes to: it is shown
            // with nothing to fill a parameter from.
            if name == words::NOTFOUND {
                if params.is_empty() {
                    notfound = Some(routes.len());
                } else {
                    self.ruled(file, row.path.span, ids::NOTFOUND_PARAMETERS, ids::NOTFOUND_PARAMETERS.remedy());
                }
            }
            route_of.push(Some(routes.len()));
            by_name.insert(name, routes.len());
            routes.push(TableRoute { row, params, parent, parent_fills });
        }
        let count = routes.len();
        self.table = Some(Table { file, syntax: table, routes, by_name, state: None, view: None, rows: vec![None; count], notfound });
    }

    /// For each parameter of the row a nested row is under, `above`, the
    /// position of the same name among the nested row's own, `params`:
    /// what fills the page beneath when `open` puts it up. The first that
    /// is not there is refused at the nested row's path
    /// (`routes.parent_parameter`). A path holds at most
    /// [`MAX_ROUTE_PARAMS`] parameters, so each position fits.
    fn parent_fills(&mut self, file: usize, row: &'a syn::TableRow, params: &[&str], above: &[&str]) -> Vec<u8> {
        let mut fills = Vec::new();
        for name in self.meter.each(above) {
            let position = params.iter().position(|param| param == name).and_then(|position| u8::try_from(position).ok()); // unmetered: at most MAX_ROUTE_PARAMS
            match position {
                Some(position) => fills.push(position),
                None => {
                    let kind = ids::ROUTES_PARENT_PARAMETER;
                    let message = format!("A nested row's path holds every parameter of the row it is under; this one lacks `:{name}`.");
                    let ways = [format!("add `:{name}` to the nested row's path"), "move the row out from under it".to_string()];
                    let fix = Remedy::one_of(Written::RoutesParentParameter, "", &ways, ".");
                    self.refuse(file, row.path.span, kind, message, fix);
                    break;
                }
            }
        }
        fills
    }

    /// Once every value of the program is checked: a nested row where
    /// nothing calls `open`, the one change that reads nesting, is
    /// refused at the first nested row (`routes.nesting_unused`). Said
    /// only of a program nothing else is refused in, since a refused line
    /// may have been the call.
    pub(super) fn nesting_unused(&mut self) {
        if self.calls_open {
            return;
        }
        let Some(table) = self.table.as_ref() else { return };
        let Some(route) = self.meter.each(&table.routes).find(|route| route.parent.is_some()) else { return };
        let row = route.row;
        let (file, router) = (table.file, table.syntax.name.text.as_str());
        // The call as it is written for this row: its name, then a value
        // for each parameter of its path, shown by the parameter's name.
        let mut place = format!("\"{}\"", row.name.text);
        for param in route.params.iter().take(MAX_ROUTE_PARAMS as usize) { // unmetered: at most MAX_ROUTE_PARAMS
            place.push_str(", ");
            place.push_str(param);
        }
        let ways = [
            format!("call `{}({router}, {}({place}))` where the page should arrive with the ones beneath it", words::ROUTER_OPEN, words::PATH),
            "write the row at the depth of the others".to_string(),
        ];
        let fix = Remedy::one_of(Written::RoutesNestingUnused, "", &ways, ".");
        self.ruled(file, row.span, ids::ROUTES_NESTING_UNUSED, fix);
    }

    /// The router's state, declared first among the root's states.
    pub(super) fn declare_router_state(&mut self, file: usize, info: &mut super::ComponentInfo<'a>) {
        let Some(state) = self.table.as_ref().map(|table| &table.syntax.state) else { return };
        let index = info.state_syntax.len();
        if self.member(file, info, &state.name, Member::State(index)) {
            info.state_syntax.push(state);
            if let Some(table) = self.table.as_mut() {
                table.state = Some(index);
            }
        }
    }

    /// `routes nav` written inside `component`: refused where it is
    /// (`routes.place`).
    pub(super) fn table_in_component(&mut self, file: usize, table: &'a syn::RouteTable, component: &str) {
        let at = Span::new(table.span.start, table.name.span.end);
        let fix = Remedy::written(
            Written::RoutesPlaceComponent,
            format!(
                "Move `{} {}` and its rows to the top of the file, at the left edge, above `{} {component}`.",
                words::ROUTES,
                table.name.text,
                words::COMPONENT
            ),
        );
        self.ruled(file, at, ids::ROUTES_PLACE, fix);
    }

    /// The router's start: nothing showing.
    pub(super) fn router_start(&self, state: &syn::State) -> Expr {
        Expr { span: state.value.span, ty: Ty::Router, kind: ExprKind::Call(out::Call::Router(RouterCall::New)) }
    }

    /// Whether a value of type `ty` holds an entry of the stack, or the
    /// `params` of one, inside an optional, a list, a map or a shape
    /// however deep.
    pub(super) fn holds_entry(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Shape(shape) => self.shape_entries.get(shape.0).copied().unwrap_or(false),
            Ty::TaggedEnum(id) => self.tagged_enum_entries.get(id.0).copied().unwrap_or(false),
            Ty::Optional(inner) | Ty::List(inner) => self.holds_entry(inner),
            Ty::Map { value, .. } => self.holds_entry(value),
            _ => holds_entry(ty),
        }
    }

    /// Whether a state of type `ty` may be saved: `None` when it may, and
    /// otherwise what it holds that is not saved, a router (`Some(true)`)
    /// or an entry of the stack or its `params` (`Some(false)`), inside an
    /// optional, a list, a map or a shape however deep. What is showing is
    /// not saved. This is the one place the checker decides it: a state of
    /// the root marked `persist` ([`Self::handed_refused`] with
    /// [`Handed::Persist`]) and a state a condition whose reads are saved
    /// reads ([`Self::conditions_saved`]) both ask it, and so does any next
    /// place that saves a state. The loader's rule is `kept_types`
    /// (`primer-plan`, `load_router.rs`), which refuses a saved slot of such
    /// a type.
    pub(super) fn unsaveable(&self, ty: &Ty) -> Option<bool> {
        if holds_router(ty) {
            Some(true)
        } else {
            self.holds_entry(ty).then_some(false)
        }
    }

    /// Refuses each read of a state of the root that may not be saved
    /// ([`Self::unsaveable`]) by a value the server judges after an ending,
    /// from what is saved: a task's `when` and key (`entry.value`, or
    /// `router.value` for a router). These are the
    /// bodies whose reads `save_what_conditions_read` (`primer-plan`,
    /// `builder.rs`) marks saved, but for the moment of an
    /// `after(next …)`, which is the host's clock and reads no state; a
    /// test holds the two to the same states
    /// (`what_a_condition_reads_is_refused_where_the_plan_would_save_it`).
    /// The router's own state is read freely: it is never saved.
    pub(super) fn conditions_saved(&mut self, root: usize) {
        let Some(info) = self.components.get(root) else { return };
        let file = info.file;
        let mut walk = Prepared::default();
        let mut presented_walk = Prepared::default();
        let mut found = Vec::new();
        let mut presented_found = Vec::new();
        let tasks = info.tasks.iter().flat_map(|task| std::iter::once(&task.when).chain(task.key.iter()));
        for condition in self.meter.each(tasks) {
            if let Some(read) = self.reads_unsaved(root, condition, &mut walk) {
                found.push(read);
            }
            if let Some(read) = self.reads_presented(root, condition, &mut presented_walk) {
                presented_found.push(read);
            }
        }
        for read in self.meter.each(found) {
            self.condition_refused(root, file, read);
        }
        for read in self.meter.each(presented_found) {
            let message = format!(
                "a task's `{}` and `{}` are judged from what is saved, and `{}` is not saved",
                words::WHEN,
                words::KEY,
                words::ENTRY_PRESENTED,
            );
            let fix = Remedy::here(
                Written::EntryValueSaved,
                "Keep a state updated from `presentationend=` instead of reading `presented` in a task condition.",
            );
            self.refuse(file, read.at, ids::ENTRY_VALUE, message, fix);
        }
    }

    /// The refusal of one read that [`Self::conditions_saved`] found.
    fn condition_refused(&mut self, root: usize, file: usize, read: UnsavedRead) {
        let info = self.components.get(root);
        let ty = info.and_then(|info| info.state_types.get(read.state)).and_then(Option::as_ref);
        let Some(router) = ty.and_then(|ty| self.unsaveable(ty)) else { return };
        if router {
            // No state of the root but its router holds one that checks
            // clean (`router.value`, `state.start_not_fixed`).
            self.handed_refused(file, read.at, true, Handed::Persist);
            return;
        }
        let place = format!(
            "a task's `{}` and `{}` are judged from what is saved, and an entry is not saved",
            words::WHEN,
            words::KEY
        );
        let name = info.and_then(|info| info.state_syntax.get(read.state)).map_or("", |state| state.name.text.as_str());
        // A field of a shape that holds no entry, read straight from a
        // state whose shape holds one in another field.
        let shaped = match (ty, read.field) {
            (Some(Ty::Shape(shape)), Some(index)) => self.shapes.get(shape.0).and_then(|info| {
                let read = info.fields.get(index).filter(|field| !self.holds_entry(&field.ty))?;
                let holds = info.fields.iter().find(|field| self.holds_entry(&field.ty))?; // unmetered: a shape's own fields
                Some((read.name.text.clone(), holds.name.text.clone()))
            }),
            _ => None,
        };
        let (message, fix) = match shaped {
            Some((read, holds)) => (
                format!("{place}: `{name}.{holds}` holds one"),
                Remedy::written(Written::EntryValueSavedField, format!("Keep `{read}` in a state of its own, set where `{name}` is set.")),
            ),
            None => (
                place,
                Remedy::here(
                    Written::EntryValueSaved,
                    "Keep what the condition needs in a state of its own, set where the entry is kept: `has_kept = true`, `kept_name = e.name`.",
                ),
            ),
        };
        self.refuse(file, read.at, ids::ENTRY_VALUE, message, fix);
    }

    /// Whether a value of type `ty` is an optional that holds a router or
    /// an entry of one, or its `params`: the machine compares none of them,
    /// so `x == none` and a `none` case ask whether it is given
    /// ([`ExprKind::Given`], [`out::Pattern::NotGiven`]).
    pub(super) fn asked_given(&self, ty: &Ty) -> bool {
        matches!(ty, Ty::Optional(_)) && (self.holds_entry(ty) || holds_router(ty))
    }

    /// Refuses a router (`router.value`) or an entry (`entry.value`)
    /// written at `at`, for the reason `why`, with that reason's fix.
    pub(super) fn handed_refused(&mut self, file: usize, at: Span, router: bool, why: Handed) {
        let said = self.handed_said(at, router, why);
        self.refuse(file, said.at, said.kind, said.message, said.fix);
    }

    /// What [`Self::handed_refused`] says of a router or an entry written
    /// at `at`, for the reason `why`.
    pub(super) fn handed_said(&self, at: Span, router: bool, why: Handed) -> Said {
        let name = self.router_name().unwrap_or("nav");
        let persist = || format!("Remove `{}`. What is showing is not saved; save the value that decides it, and push from that.", words::PERSIST);
        let (kind, fix) = match (router, why) {
            // A router is never given `persist` where it could be: the
            // root's router takes none, and no other state of the root
            // starts from a router.
            (true, Handed::Compared | Handed::Persist) => (ids::ROUTER_VALUE, ids::ROUTER_VALUE.remedy()),
            (true, Handed::Held | Handed::Taken) => (
                ids::ROUTER_VALUE,
                Remedy::written(Written::RouterValueHeld, format!("Hand the router by itself, as a `{}` prop or parameter.", words::ROUTER_TYPE)),
            ),
            (true, Handed::Host) => (
                ids::ROUTER_VALUE,
                Remedy::written(
                    Written::RouterValueHost,
                    format!(
                        "Hand the value the host needs: `{} {}({name}) {{ {case} {}(entry) => entry.name, {case} {none} => \"\" }}`.",
                        words::MATCH,
                        words::TOP,
                        words::SOME,
                        case = words::CASE,
                        none = words::NONE
                    ),
                ),
            ),
            (false, Handed::Compared) => (ids::ENTRY_VALUE, ids::ENTRY_VALUE.remedy()),
            (false, Handed::Persist) => (ids::ENTRY_VALUE, Remedy::written(Written::EntryValuePersist, persist())),
            (false, Handed::Held | Handed::Host) => {
                (ids::ENTRY_VALUE, Remedy::written(Written::EntryValueHost, "Hand the value the host needs: `e.name`, `e.params.id`.".to_string()))
            }
            // A host's type that holds an entry is refused where it is
            // written (`Handed::Host`), so no program reaches this; the
            // gate keeps its last word.
            (false, Handed::Taken) => (ids::ENTRY_VALUE, ids::ENTRY_VALUE.remedy()),
        };
        Said { at, kind, message: kind.rule.to_string(), fix }
    }

    /// Whether `expr`, written at `cx`, is a name in reach there of a value
    /// of the type `Router`: a prop, a state, a derive, or a value an
    /// action receives or a `let` names.
    fn names_router(&self, cx: &Cx<'a>, expr: &syn::Expr) -> bool {
        self.names_type(cx, expr, &Ty::Router)
    }

    /// Whether `expr`, written at `cx`, is a name in reach there of a value
    /// of the type `ty`, as [`Self::names_router`] reads one.
    fn names_type(&self, cx: &Cx<'a>, expr: &syn::Expr, want: &Ty) -> bool {
        let syn::ExprKind::Name(name) = &expr.kind else { return false };
        let info = cx.component().and_then(|component| self.components.get(component));
        let ty = match self.find(cx, name, Space::Value) {
            Found::Local(local) => cx.local_type(local),
            Found::Member(Member::Prop(prop)) => info.and_then(|info| info.props.get(prop)).map(|field| &field.ty),
            Found::Member(Member::State(state)) => info.and_then(|info| info.state_types.get(state)).and_then(Option::as_ref),
            Found::Member(Member::Derive(derive)) => info.and_then(|info| info.derive_types.get(derive)).and_then(Option::as_ref),
            _ => None,
        };
        ty == Some(want)
    }

    /// Whether a call of `name` at `cx` is the author's own: a function, an
    /// action, or a prop of type `action` of that name in reach there. A
    /// call resolves to it before the router's function of that name,
    /// which is not reached there.
    pub(super) fn authors_own(&self, cx: &Cx<'a>, name: &str) -> bool {
        match self.find(cx, name, Space::Value) {
            Found::Item(Item::Function(_)) | Found::Member(Member::Action(_)) => true,
            Found::Member(Member::Prop(prop)) => {
                let ty = cx.component().and_then(|component| self.components.get(component)).and_then(|info| info.props.get(prop)).map(|field| &field.ty);
                matches!(ty, Some(Ty::Action(_))) || matches!(ty, Some(Ty::Optional(inner)) if matches!(**inner, Ty::Action(_)))
            }
            _ => false,
        }
    }

    /// A call of one of the router's functions where a value is written:
    /// `top(nav)` and `depth(nav)`, and a change, `push(nav, path(…))`,
    /// `back(nav)`, `replace`, `go`, `open` and `empty`, each of the router
    /// it is handed first; `path(…)` and `stack(nav)`, which are not values
    /// here. `None` when `name` is none of them or this is no table
    /// program. The one place that notes the program calls `open`
    /// ([`Self::nesting_unused`]), wherever the call is written.
    pub(super) fn router_call(&mut self, cx: &mut Cx<'a>, span: Span, name: &'a syn::Name, arguments: &'a [syn::Argument]) -> Option<Expr> {
        self.router_name()?;
        let text = name.text.as_str();
        if !ROUTER_FUNCTIONS.contains(&text) || self.authors_own(cx, text) { // unmetered: a fixed list of words
            return None;
        }
        let file = cx.file();
        self.calls_open |= text == words::ROUTER_OPEN;
        if text == words::QUERY {
            return Some(self.query_call(cx, span, arguments));
        }
        if self.refuse_spread_arguments(file, arguments, &format!("`{text}`")) {
            return Some(super::poisoned(span));
        }
        let change = match text {
            words::PATH => {
                self.location(file, span, Location::Other);
                return Some(super::poisoned(span));
            }
            words::STACK => {
                self.ruled(file, span, ids::ROUTER_VALUE, ids::ROUTER_VALUE.remedy());
                return Some(super::poisoned(span));
            }
            words::PUSH => Some(Change::Push),
            words::BACK => Some(Change::Back),
            words::REPLACE => Some(Change::Replace),
            words::GO => Some(Change::Go),
            words::EMPTY => Some(Change::Empty),
            words::ROUTER_OPEN => Some(Change::Open),
            _ => None,
        };
        // A change takes what the plan's op pops: the router, and a place
        // where it shows one; `top` and `depth` take the router alone.
        let takes = change.and_then(|change| Instr::Router(change.op()).stack_effect()).map_or(1, |(pops, _)| pops as usize);
        let (Some(first), true) = (arguments.first(), arguments.len() == takes) else {
            let router = self.router_name().unwrap_or_default();
            let fix = match change {
                Some(Change::Push | Change::Replace | Change::Go | Change::Open) => format!(
                    "Hand `{text}` the router, then the place it shows: `{router} = {text}({router}, {}(\"{}\"))`.",
                    words::PATH,
                    self.first_route()
                ),
                Some(Change::Back | Change::Empty) => format!("Hand `{text}` the router alone: `{router} = {text}({router})`."),
                None => format!("Hand `{text}` the router alone: `{text}({router})`."),
            };
            self.ruled(file, span, ids::CALL_ARGUMENTS, Remedy::written(Written::RouterCallArguments, fix));
            return Some(super::poisoned(span));
        };
        if let Some(given) = &first.name {
            self.in_order_named(file, text, given, first.value_at);
            return Some(super::poisoned(span));
        }
        let router = self.expr(cx, &first.value, Some(Want::Hint(&Ty::Router)));
        if is_poison(&router.ty) {
            return Some(super::poisoned(span));
        }
        if router.ty != Ty::Router {
            self.ruled(file, first.value.span, ids::ROUTER_VALUE, ids::ROUTER_VALUE.remedy());
            return Some(super::poisoned(span));
        }
        let router = Box::new(router);
        let Some(change) = change else {
            return Some(if text == words::TOP {
                Expr { span, ty: Ty::Optional(Box::new(Ty::Entry)), kind: ExprKind::Call(out::Call::Router(RouterCall::Top { router })) }
            } else {
                Expr { span, ty: Ty::Number, kind: ExprKind::Call(out::Call::Router(RouterCall::Depth { router })) }
            });
        };
        let place = match arguments.get(1) {
            Some(argument) => {
                if let Some(given) = &argument.name {
                    self.in_order_named(file, text, given, argument.value_at);
                }
                match self.router_place(cx, &argument.value) {
                    Some(place) => Some(Box::new(place)),
                    None => return Some(super::poisoned(span)),
                }
            }
            None => None,
        };
        Some(Expr { span, ty: Ty::Router, kind: ExprKind::Call(out::Call::Router(RouterCall::Change { change, router, place })) })
    }

    /// `query(e, "code")`: an entry, and the name of a value of its query
    /// written in quotes (`query.name`). The one place a query is read. An
    /// entry that may be `none` and a value of another type are refused as
    /// any value that does not fit its place is (`optional.unguarded`,
    /// `type.mismatch`).
    fn query_call(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Expr {
        let file = cx.file();
        if self.refuse_spread_arguments(file, arguments, &format!("`{}`", words::QUERY)) {
            return super::poisoned(span);
        }
        let [entry, name] = arguments else {
            self.ruled(file, span, ids::CALL_ARGUMENTS, ids::CALL_ARGUMENTS.remedy());
            return super::poisoned(span);
        };
        for argument in [entry, name] {
            if let Some(given) = &argument.name {
                self.in_order_named(file, words::QUERY, given, argument.value_at);
                return super::poisoned(span);
            }
        }
        let checked = self.value(cx, &entry.value, &Ty::Entry, Expected::by(Plain::Refused));
        let syn::ExprKind::Text(written) = &name.value.kind else {
            self.ruled(file, name.value.span, ids::QUERY_NAME, ids::QUERY_NAME.remedy());
            return super::poisoned(span);
        };
        if checked.ty != Ty::Entry {
            return super::poisoned(span);
        }
        self.meter.charge(written.len());
        Expr { span, ty: Ty::Text, kind: ExprKind::Call(out::Call::Router(RouterCall::Query { entry: Box::new(checked), name: written.clone() })) }
    }

    /// `empty(nav)` written where a yes or no is asked, which `got` is
    /// when it is that call (`stack.empty_asked`): it gives a router, which
    /// answers no question. Whether it was one, refused.
    pub(super) fn empty_asked(&mut self, file: usize, got: &Expr) -> bool {
        let ExprKind::Call(out::Call::Router(RouterCall::Change { change: Change::Empty, router, .. })) = &got.kind else { return false };
        let name = self.written_at(file, router.span).or(self.router_name()).unwrap_or_default();
        let message = format!("`{}({name})` empties the stack: it gives the router with nothing showing, and answers no question.", words::EMPTY);
        let fix = Remedy::written(Written::StackEmptyAsked, format!("Ask whether nothing is showing with `{}({name}) == 0`.", words::DEPTH));
        self.refuse(file, got.span, ids::STACK_EMPTY_ASKED, message, fix);
        true
    }

    /// `nav = push(nav, path(…))`, `nav = back(nav)`, or `nav = value`
    /// with a router the action was handed: the root's router written, in
    /// an action of the root, from a router. Whether the action may then
    /// show a component that was not showing, and so needs the person's
    /// phone, is said of its whole body once its lines are checked
    /// ([`Self::handing`], [`Self::grows_router`]), as the plan says it.
    pub(super) fn router_assign(&mut self, cx: &mut Cx<'a>, span: Span, state: usize, value: &'a syn::Expr) -> Option<Step> {
        let router = self.router_name()?;
        let file = cx.file();
        let typed = self.expr(cx, value, Some(Want::Hint(&Ty::Router)));
        if is_poison(&typed.ty) {
            return None;
        }
        if typed.ty != Ty::Router {
            let fix = Remedy::written(
                Written::RouterValueAssigned,
                format!(
                    "Write `{router} = {}({router}, {}(\"{}\"))`, or assign a router an action was handed: `{} commit(value: {})` with `{router} = value`.",
                    words::PUSH,
                    words::PATH,
                    self.first_route(),
                    words::ACTION,
                    words::ROUTER_TYPE
                ),
            );
            self.ruled(file, value.span, ids::ROUTER_VALUE, fix);
            return None;
        }
        Some(Step::Assign { span, state, value: typed })
    }

    /// What the body an action of `component` is written as holds of the
    /// root's router ([`Handing`]): `steps` are its lines, `receives` what
    /// it takes, and `works` the component's actions, each one it runs on
    /// a line settled before it. A line that runs an action is written as
    /// that action's lines in its place, so what they hold is this body's
    /// too, but for what that action receives: in its place, that is a
    /// local holding this line's argument, and the argument is read here.
    /// Every line, beneath an `if` or not, before the write or after it,
    /// is looked at: the plan's rule is over the whole body. A function's
    /// body is written in its place too, but it reads only what it
    /// receives, locals there, so its argument is what is read. One line
    /// and one node cost a unit. Nothing outside a table program's root.
    pub(super) fn handing(&self, component: usize, steps: &[Step], receives: &[out::FieldDecl], works: &[ActionWork]) -> Handing {
        let mut found = Handing::default();
        if component != self.root || self.router_name().is_none() {
            return found;
        }
        let mut left: Vec<&Step> = steps.iter().collect(); // unmetered: charged as each is taken
        while let Some(step) = left.pop() {
            if !self.meter.charge(1) {
                break;
            }
            let read = |value: &Expr, found: &mut Handing| self.handed_read(component, receives, value, found);
            match step {
                Step::Assign { state, value, .. } => {
                    found.stores |= self.is_router_state(component, *state);
                    read(value, &mut found);
                }
                Step::Let { value, .. } => read(value, &mut found),
                Step::If { condition, then, otherwise, .. } => {
                    left.extend(self.meter.each(then.iter()));
                    left.extend(self.meter.each(otherwise.iter().flatten()));
                    read(condition, &mut found);
                }
                Step::Match { subject, cases, .. } => {
                    left.extend(self.meter.each(cases.iter().flat_map(|case| case.steps.iter())));
                    read(subject, &mut found);
                }
                Step::Request { .. } | Step::Clear { .. } | Step::Refresh { .. } | Step::Fire { .. } => {}
                Step::Haptic { preset, intensity, .. } => {
                    read(preset, &mut found);
                    if let Some(intensity) = intensity {
                        read(intensity, &mut found);
                    }
                }
                Step::SendInto { arguments, .. } | Step::Send { arguments, .. } => {
                    for argument in self.meter.each(arguments.iter()) {
                        read(&argument.value, &mut found);
                    }
                }
                Step::Action { action, arguments, .. } => {
                    if let Some(run) = works.get(*action) {
                        found = found.with(run.handing.in_place());
                    }
                    for argument in self.meter.each(arguments.iter()) {
                        read(argument, &mut found);
                    }
                }
                Step::Prop { arguments, .. } => {
                    for argument in self.meter.each(arguments.iter()) {
                        read(argument, &mut found);
                    }
                }
            }
        }
        found
    }

    /// Marks in `found` each router of the root's apart from its router,
    /// and each router the action receives, that `value` reads, however
    /// deep in it ([`Self::handing`]). Walked iteratively so nested `match`
    /// subjects never deepen the call stack. One node costs a unit.
    fn handed_read(&self, component: usize, receives: &[out::FieldDecl], value: &Expr, found: &mut Handing) {
        let root = self.components.get(component);
        let router = |ty: Option<&Option<Ty>>| matches!(ty, Some(Some(Ty::Router)));
        let mut work = vec![value];
        while let Some(value) = work.pop() {
            if !self.meter.charge(1) {
                return;
            }
            if let ExprKind::Read(read) = &value.kind {
                match read {
                    out::Read::Parameter(index) => found.received |= receives.get(*index).is_some_and(|field| field.ty == Ty::Router),
                    out::Read::Derive(index) => found.kept |= root.is_some_and(|root| router(root.derive_types.get(*index))),
                    out::Read::State(index) => {
                        found.kept |= !self.is_router_state(component, *index) && root.is_some_and(|root| router(root.state_types.get(*index)));
                    }
                    // The routers what was matched reads.
                    out::Read::Matched(id) => {
                        if let Some(subject) = self.matched_subject(*id) {
                            work.push(subject);
                        }
                    }
                    out::Read::Prop(_)
                    | out::Read::Fact(_)
                    | out::Read::Resource(_)
                    | out::Read::Value { .. }
                    | out::Read::AppOpen
                    | out::Read::Mutation(_)
                    | out::Read::Asked(_)
                    | out::Read::Let(_) => {}
                }
            }
            value.each_part(&mut |part| work.push(part));
        }
    }

    /// A line that is a call of one of the router's changes on its own,
    /// which changes nothing (`router.line`): `push(nav, path(…))`, a
    /// change handed no router, such as `go(home)`, or `back` alone.
    /// Whether it was one. Whatever is in reach of that name, the author's
    /// own function, action or action prop among them, is what the line
    /// names, and in a program with no table the name is unknown, as any
    /// other.
    /// The fix stores the change: as written when its first value is the
    /// router ([`Self::router_value`]), and otherwise the same change
    /// handed the router and a place. In a component it hands the change
    /// to the root.
    pub(super) fn router_line(&mut self, cx: &Cx<'a>, call: &'a syn::Expr) -> bool {
        let Some(router) = self.router_name() else { return false };
        let (name, arguments): (&'a str, &'a [syn::Argument]) = match &call.kind {
            syn::ExprKind::Name(name) => (name.as_str(), &[]),
            syn::ExprKind::Call { name, arguments } => (name.text.as_str(), arguments.as_slice()),
            _ => return false,
        };
        if !words::ROUTER_CHANGES.contains(&name) || !matches!(self.find(cx, name, Space::Value), Found::Nothing) { // unmetered: six words
            return false;
        }
        let (stored, written) = if arguments.first().is_some_and(|first| self.router_value(cx, &first.value)) {
            (self.written_at(cx.file(), call.span).map_or_else(|| name.to_string(), str::to_string), Written::RouterLine)
        } else {
            (self.router_change(cx, router, name, arguments), Written::RouterLineBuilt)
        };
        let message = format!("`{name}` gives a router and changes nothing by itself.");
        let root = cx.component().and_then(|component| self.components.get(component)).is_some_and(|info| info.root);
        let fix = if root {
            Remedy::written(written, format!("Store what it gives: `{router} = {stored}`."))
        } else {
            Remedy::written(
                Written::RouterLineComponent,
                format!(
                    "Hand the result to the root: `{}=commit({stored})`, where `commit` is an action prop the root fills with an action that assigns it.",
                    words::PRESS
                ),
            )
        };
        self.refuse(cx.file(), call.span, ids::ROUTER_LINE, message, fix);
        true
    }

    /// Whether `value`, written at `cx`, is meant as a router: the root's
    /// router, a name in reach of a value of the type `Router`, the
    /// router's name where nothing in reach has it, as in a component's
    /// own action ([`Self::router_outside_root`]), or one of the router's
    /// changes handed one, as `empty(nav)` is in `push(empty(nav), …)`.
    fn router_value(&self, cx: &Cx<'a>, value: &syn::Expr) -> bool {
        if self.is_router(cx, value) || self.router_out_of_reach(cx, value) || self.names_router(cx, value) {
            return true;
        }
        let syn::ExprKind::Call { name, arguments } = &value.kind else { return false };
        words::ROUTER_CHANGES.contains(&name.text.as_str()) // unmetered: six words
            && matches!(self.find(cx, &name.text, Space::Value), Found::Nothing)
            && arguments.first().is_some_and(|first| self.router_value(cx, &first.value))
    }

    /// The change `name` written whole, for a fix: handed `router`, and a
    /// place when it takes one. The place is a `path(…)` or a `Location`
    /// among `arguments`, as written; else the first value, a route's name
    /// or address quoted into `path("…")`, or a name otherwise taken as a
    /// route's; else the table's first route.
    fn router_change(&self, cx: &Cx<'a>, router: &str, name: &str, arguments: &'a [syn::Argument]) -> String {
        if name == words::BACK || name == words::EMPTY {
            return format!("{name}({router})");
        }
        let routed = |route: &str| format!("{}(\"{route}\")", words::PATH);
        let written = arguments.iter().map(|argument| &argument.value).find(|value| match &value.kind { // unmetered: what one line hands
            syn::ExprKind::Call { name, .. } => name.text == words::PATH,
            syn::ExprKind::Name(_) => self.names_type(cx, value, &Ty::Place),
            _ => false,
        });
        let place = match (written.and_then(|value| self.written_at(cx.file(), value.span)), arguments.first().map(|first| &first.value.kind)) {
            (Some(written), _) => written.to_string(),
            (None, Some(syn::ExprKind::Name(written))) => routed(written),
            (None, Some(syn::ExprKind::Text(text))) => {
                let route = self.table.as_ref().and_then(|table| self.meter.each(table.routes.iter()).find(|route| route.row.name.text == *text || route.row.path.text == *text));
                routed(route.map_or(self.first_route(), |route| route.row.name.text.as_str()))
            }
            (None, _) => routed(self.first_route()),
        };
        format!("{name}({router}, {place})")
    }

    /// A non-root component's line that writes the router, which only the
    /// root does (`flow.outside_root`). Whether it was one.
    pub(super) fn router_outside_root(&mut self, cx: &Cx<'a>, name: &'a syn::Name, value: &'a syn::Expr) -> bool {
        if self.router_name() != Some(name.text.as_str()) {
            return false;
        }
        let word = match &value.kind {
            syn::ExprKind::Call { name, .. } => name.text.as_str(),
            _ => name.text.as_str(),
        };
        self.outside_root(cx, name.span, word);
        true
    }

    /// The place a change is handed, `open`'s too: `path(…)`, or a name of
    /// a `Location`, as an action receives one. Anything else is refused
    /// with what it was meant as (`router.location`).
    fn router_place(&mut self, cx: &mut Cx<'a>, value: &'a syn::Expr) -> Option<Expr> {
        let file = cx.file();
        match &value.kind {
            syn::ExprKind::Call { name, arguments } if name.text == words::PATH && !self.authors_own(cx, words::PATH) => self.path_call(cx, value.span, arguments),
            syn::ExprKind::Name(_) if self.names_type(cx, value, &Ty::Place) => Some(self.expr(cx, value, Some(Want::Hint(&Ty::Place)))),
            // A value whose type was refused already, such as what an
            // action receives in a component a refused line left unsure.
            syn::ExprKind::Name(_) if self.names_type(cx, value, &super::types::poison()) => Some(super::poisoned(value.span)),
            syn::ExprKind::Text(text) => {
                let route = self.table.as_ref().and_then(|table| table.routes.iter().find(|route| route.row.path.text == *text)); // unmetered: the table's rows
                let location = route.map_or(Location::Other, |route| Location::Text(route.row.name.text.clone()));
                self.location(file, value.span, location);
                None
            }
            syn::ExprKind::Name(written) if self.table.as_ref().is_some_and(|table| table.by_name.contains_key(written.as_str())) => {
                self.location(file, value.span, Location::Name(written.clone()));
                None
            }
            _ => {
                self.location(file, value.span, Location::Other);
                None
            }
        }
    }

    /// Refuses a place that is not `path(…)` (`router.location`).
    fn location(&mut self, file: usize, at: Span, location: Location) {
        let fix = match location {
            Location::Text(route) => Remedy::written(Written::RouterLocationText, format!("Write `{}(\"{route}\")`.", words::PATH)),
            Location::Name(route) => Remedy::written(Written::RouterLocationName, format!("Write `{}(\"{route}\")`, with the name quoted.", words::PATH)),
            Location::Other => Remedy::written(
                Written::RouterLocationOther,
                format!("Write `{}(\"<route>\")` with one of this table's routes: {}.", words::PATH, self.routes_named()),
            ),
        };
        self.ruled(file, at, ids::ROUTER_LOCATION, fix);
    }

    /// Refuses a route's name that the table has no row for
    /// (`path.unknown`).
    pub(super) fn path_unknown(&mut self, file: usize, name: &str, at: Span) {
        // A row the reader refused may be the route named.
        if self.table_unsure() {
            return;
        }
        let fix = match self.table {
            Some(_) => Remedy::written(Written::PathUnknown, format!("Write one of: {}; or add a row for it to `{}`.", self.routes_named(), words::ROUTES)),
            None => Remedy::written(Written::PathUnknownNoTable, format!("Add `{}` at the top of the root's file, with a row named `{name}`.", words::ROUTES)),
        };
        self.ruled(file, at, ids::PATH_UNKNOWN, fix);
    }

    /// The route a name written in quotes is, refusing one the table has
    /// no row for.
    pub(super) fn route_named(&mut self, file: usize, name: &str, at: Span) -> Option<usize> {
        let found = self.table.as_ref().and_then(|table| table.by_name.get(name).copied());
        if let Some(route_idx) = found {
            self.record_quoted_ref(
                file,
                at,
                crate::refs::SymbolId::Route { component: ComponentId(self.root), index: route_idx },
                crate::refs::RefKind::RouteRef,
            );
        } else {
            self.path_unknown(file, name, at);
        }
        found
    }

    /// `path("detail", id)`: a route of the table and a text for each
    /// parameter its path names, in order (`path.parameters`).
    pub(super) fn path_call(&mut self, cx: &mut Cx<'a>, span: Span, arguments: &'a [syn::Argument]) -> Option<Expr> {
        let file = cx.file();
        if self.refuse_spread_arguments(file, arguments, &format!("`{}`", words::PATH)) {
            return None;
        }
        let Some(first) = arguments.first() else {
            self.location(file, span, Location::Other);
            return None;
        };
        if let Some(given) = &first.name {
            self.in_order_named(file, words::PATH, given, first.value_at);
            return None;
        }
        let route = match &first.value.kind {
            syn::ExprKind::Text(text) => self.route_named(file, text, first.value.span)?,
            syn::ExprKind::Name(written) if self.table.as_ref().is_some_and(|table| table.by_name.contains_key(written.as_str())) => {
                self.location(file, first.value.span, Location::Name(written.clone()));
                return None;
            }
            _ => {
                self.location(file, first.value.span, Location::Other);
                return None;
            }
        };
        let (route_name, params): (&'a str, Vec<&'a str>) = self
            .table
            .as_ref()
            .and_then(|table| table.routes.get(route))
            .map(|route| (route.row.name.text.as_str(), route.params.clone()))
            .unwrap_or_default();
        let values = arguments.get(1..).unwrap_or_default();
        if let Some(missing) = params.get(values.len()) {
            self.ruled(file, span, ids::PATH_PARAMETERS, Remedy::written(Written::PathParamMissing, format!("Give `{missing}`.")));
            return None;
        }
        if let Some(extra) = values.get(params.len()) {
            let fix = Remedy::written(Written::PathParamExtra, format!("Remove the value `{route_name}` has no parameter for."));
            self.ruled(file, extra.value.span, ids::PATH_PARAMETERS, fix);
            return None;
        }
        let mut checked = Vec::new();
        let mut refused = false;
        for argument in self.meter.each(values) {
            if let Some(given) = &argument.name {
                self.in_order_named(file, words::PATH, given, argument.value_at);
            }
            let value = self.expr(cx, &argument.value, Some(Want::Hint(&Ty::Text)));
            match &value.ty {
                Ty::Text => {}
                ty if is_poison(ty) => refused = true,
                Ty::Number => {
                    let written = self.written_at(file, argument.value.span).unwrap_or("count");
                    let fix = Remedy::written(Written::PathParamNumber, format!("Give text: this value is a number, so write it in a text, `` `${{{written}}}` ``."));
                    self.ruled(file, argument.value.span, ids::PATH_PARAMETERS, fix);
                    refused = true;
                }
                _ => {
                    self.ruled(file, argument.value.span, ids::PATH_PARAMETERS, ids::PATH_PARAMETERS.remedy());
                    refused = true;
                }
            }
            checked.push(value);
        }
        if refused {
            return None;
        }
        Some(Expr { span, ty: Ty::Place, kind: ExprKind::Call(out::Call::Router(RouterCall::Path { route, values: checked })) })
    }

    /// A field of an entry of the stack: `id`, `name`, `params` and `presented`.
    pub(super) fn entry_field(&mut self, cx: &Cx<'a>, name: &'a syn::Name) -> Option<(out::Field, Ty)> {
        let field = match name.text.as_str() {
            words::ENTRY_ID => (out::Field::Entry(EntryField::Id), Ty::Number),
            words::ENTRY_NAME => (out::Field::Entry(EntryField::Name), Ty::Text),
            words::ENTRY_PARAMS => (out::Field::Entry(EntryField::Params), Ty::Params),
            words::ENTRY_PRESENTED => (out::Field::Entry(EntryField::Presented), Ty::Boolean),
            _ => {
                self.ruled(cx.file(), name.span, ids::SHAPE_UNKNOWN_FIELD, ids::SHAPE_UNKNOWN_FIELD.remedy());
                return None;
            }
        };
        Some(field)
    }

    /// A parameter read from an entry's `params`: checked against the
    /// routes the entry could be. Only the row's own entry (`row`) is
    /// known to be the row's route; any other entry read there, such as
    /// `top(nav)`, and every entry elsewhere could be any route.
    pub(super) fn entry_param(&mut self, cx: &Cx<'a>, name: &'a syn::Name, row: bool) -> Option<(out::Field, Ty)> {
        let table = self.table.as_ref()?;
        let candidates: Vec<usize> = match cx.entry_route.filter(|_| row) {
            Some(route) => vec![route],
            None => (0..table.routes.len()).collect(),
        };
        self.meter.charge(candidates.len());
        let mut at = Vec::new();
        let mut lacks = false;
        for route in self.meter.each(candidates) {
            let position = table.routes.get(route).and_then(|route| route.params.iter().position(|param| *param == name.text)); // unmetered: at most MAX_ROUTE_PARAMS
            match position.and_then(|position| u16::try_from(position).ok()) {
                Some(position) => at.push((route, position)),
                None => lacks = true,
            }
        }
        if lacks || at.is_empty() {
            self.ruled(cx.file(), name.span, ids::PATH_PARAMETERS, ids::PATH_PARAMETERS.remedy());
            return None;
        }
        Some((out::Field::Entry(EntryField::Param { name: name.text.clone(), at }), Ty::Text))
    }

    /// `presentation=`, `detent=` or `swipe=` written where no row of the
    /// stack is: on an element of `component`, or on a use of `used`.
    pub(super) fn row_word_misplaced(&mut self, file: usize, name: &'a syn::Name, value: &'a syn::Expr, shown: &str) {
        match name.text.as_str() {
            words::PRESENTATION => {
                // The author's word, quoted, when it is one of the words.
                let worded = words::PRESENTATION_WORDS;
                let word = match &value.kind {
                    syn::ExprKind::Name(word) | syn::ExprKind::Text(word) => worded.position(word).and_then(|at| worded.words.get(at).copied()),
                    syn::ExprKind::None => Some(words::NONE),
                    _ => None,
                };
                let fix = Remedy::written(
                    Written::PresentationPlace,
                    format!("Move it to the row in the root's view that shows this: `{shown}() {}`.", worded.written(word.unwrap_or(words::SHEET))),
                );
                self.ruled(file, name.span, ids::PRESENTATION_PLACE, fix);
            }
            words::DETENT => self.ruled(file, name.span, ids::DETENT_PLACE, ids::DETENT_PLACE.remedy()),
            words::PRESENTATION_TIMING => self.ruled(file, name.span, ids::PRESENTATION_TIMING_PLACE, ids::PRESENTATION_TIMING_PLACE.remedy()),
            words::PRESENTATIONEND => self.ruled(file, name.span, ids::VIEW_EVENT, ids::VIEW_EVENT.remedy()),
            _ => self.ruled(file, name.span, ids::SWIPE_PLACE, ids::SWIPE_PLACE.remedy()),
        }
    }

    /// A `for` over `stack(…)` in the view of a component that is not the
    /// root (`stack.place`).
    pub(super) fn stack_outside_root(&mut self, file: usize, span: Span, item: &str) {
        let router = self.router_name().unwrap_or_default();
        let fix = Remedy::written(
            Written::StackPlaceComponent,
            format!(
                "Write it in the root's view: `{} {item} in {}({router}) {}={item}.{}`. A component is given what it needs as props.",
                words::FOR,
                words::STACK,
                words::KEY,
                words::ENTRY_ID
            ),
        );
        self.ruled(file, for_word(span), ids::STACK_PLACE, fix);
    }

    /// The root's view in a table program: the one `for` over the stack,
    /// with nothing around it, whose rows say which component each route
    /// shows and how. A line around the `for` is `stack.place` at the
    /// `for`, and nothing else is said about it; nothing else is drawn
    /// there (`root.draws`).
    ///
    /// What it concludes is about the table and the whole root: when a line
    /// the reader refused may have been part of either, it says nothing,
    /// and the refusals it would have given are let go.
    pub(super) fn stack_view(&mut self) {
        let unsure = self.table.is_some() && (self.table_unsure() || self.root_incomplete());
        let before = self.refusals.len();
        self.stack_view_checked();
        if unsure {
            self.refusals.truncate(before);
        }
    }

    fn stack_view_checked(&mut self) {
        let root = self.root;
        let Some(router) = self.router_name() else { return };
        let Some(info) = self.components.get(root) else { return };
        let file = info.file;
        let root_syntax: &'a syn::Component = info.syntax;
        self.meter.note_span(file, root_syntax.span);
        let root_name = &root_syntax.name;
        // An author's own `stack` in reach of the root is what `stack(…)`
        // calls there: no `for` of the root's view is then over the stack.
        let listed = !self.authors_own(&self.cx(Site::Component(root)), words::STACK);
        let item_word = "e";
        let not_listed = |checker: &mut Self| {
            let fix = Remedy::written(
                Written::StackNotListed,
                format!(
                    "Write, as the root's view, `{} {item_word} in {}({router}) {}={item_word}.{}` with the component for each route beneath it.",
                    words::FOR,
                    words::STACK,
                    words::KEY,
                    words::ENTRY_ID
                ),
            );
            checker.ruled(file, root_name.span, ids::STACK_NOT_LISTED, fix);
        };
        let Some(nodes) = self.table.as_ref().and_then(|table| table.view) else {
            not_listed(self);
            return;
        };
        let draws = |checker: &mut Self, at: Span| checker.ruled(file, at, ids::ROOT_DRAWS, ids::ROOT_DRAWS.remedy());
        let mut the_for = None;
        // Whether the stack is listed behind a line around it: the one
        // mistake is the one refusal, and its rows are not checked.
        let mut behind = false;
        // The name the first `for` over the stack gives each entry, which
        // `stack.twice`'s fix writes the first route's line with.
        let mut first_item: &'a str = item_word;
        for node in self.meter.each(nodes) {
            match node {
                syn::Node::For { span, item, index, list, attributes, body, comments: _ } if listed && is_stack(list) => {
                    if the_for.is_some() || behind {
                        let fix = self.stack_twice_fix(first_item);
                        self.ruled(file, for_word(*span), ids::STACK_TWICE, fix);
                    } else {
                        first_item = item.text.as_str();
                        the_for = Some((*span, item, index.as_ref(), list, attributes.as_slice(), body.as_slice()));
                    }
                }
                node => match holds_stack(std::slice::from_ref(node), None).filter(|_| listed) {
                    // A line around the `for`: an element, at any depth,
                    // or a side of an `if`.
                    Some((span, _, _)) if the_for.is_some() || behind => {
                        let fix = self.stack_twice_fix(first_item);
                        self.ruled(file, for_word(span), ids::STACK_TWICE, fix);
                    }
                    Some((span, holder, item)) => {
                        first_item = item;
                        behind = true;
                        let fix = match holder {
                            Some(holder) => Remedy::written(
                                Written::StackPlaceBehind,
                                format!(
                                    "Write the `{}` straight under `{}`, and move the `{holder}`'s layout into the component each row shows.",
                                    words::FOR,
                                    words::VIEW
                                ),
                            ),
                            None => ids::STACK_PLACE.remedy(),
                        };
                        self.ruled(file, for_word(span), ids::STACK_PLACE, fix);
                    }
                    None => draws(self, node_span(node)),
                },
            }
        }
        if behind {
            return;
        }
        let Some((span, item, index, list, attributes, body)) = the_for else {
            not_listed(self);
            return;
        };
        self.stack_for(StackFor { file, span, item, index, list, attributes, body });
    }

    /// The one `for` over the stack: `for e in stack(nav) key=e.id`, and
    /// its rows.
    fn stack_for(&mut self, line: StackFor<'a>) {
        let StackFor { file, span, item, index, list, attributes, body } = line;
        let root = self.root;
        let own = self.cx(Site::Component(root));
        // The list: the router, alone.
        if let syn::ExprKind::Call { arguments, .. } = &list.kind {
            if self.refuse_spread_arguments(file, arguments, &format!("`{}`", words::STACK)) {
                return;
            }
            match arguments.as_slice() {
                [argument] if argument.name.is_none() && self.is_router(&own, &argument.value) => {
                    if let Some(state_idx) = self.table.as_ref().and_then(|t| t.state) {
                        let written = self.router_name();
                        self.record_ref(
                            file,
                            argument.value.span,
                            crate::refs::SymbolId::State {
                                component: ComponentId(root),
                                index: state_idx,
                            },
                            crate::refs::RefKind::Read,
                            written,
                        );
                    }
                }
                [argument, ..] => {
                    self.ruled(file, argument.value.span, ids::ROUTER_VALUE, ids::ROUTER_VALUE.remedy());
                    return;
                }
                [] => {
                    self.ruled(file, list.span, ids::CALL_ARGUMENTS, ids::CALL_ARGUMENTS.remedy());
                    return;
                }
            }
        }
        let item_name = item.text.as_str();
        let key_fix = |item_name: &str| Remedy::written(Written::StackKey, format!("Write `{}={item_name}.{}`.", words::KEY, words::ENTRY_ID));
        let mut key_seen = false;
        for attribute in self.meter.each(attributes) {
            if attribute.name.text != words::KEY || key_seen {
                self.ruled(file, attribute.name.span, ids::STACK_KEY, key_fix(item_name));
            } else {
                key_seen = true;
                if !item_field(&attribute.value, item_name, words::ENTRY_ID) {
                    self.ruled(file, attribute.value.span, ids::STACK_KEY, key_fix(item_name));
                }
            }
        }
        if !key_seen {
            self.ruled(file, for_word(span), ids::STACK_KEY, key_fix(item_name));
        }
        if let Some(index) = index {
            self.ruled(file, index.span, ids::STACK_KEY, key_fix(item_name));
        }
        self.not_reserved(file, item, super::names::Declares::Value);
        self.row_name_free(&own, item, "item");
        let count = self.table.as_ref().map_or(0, |table| table.routes.len());
        // Which routes have a row, and which are refused already.
        let mut covered = vec![false; count]; // unmetered: one for each route, which the table charged
        // Whether every route is covered at once, by a row refused or a
        // `match` of the route: said once, not written into each slot.
        let mut all_covered = false;
        // No route before this one is uncovered: it only moves on, as
        // routes are only ever covered.
        let mut free = 0usize;
        let mut named = Named::new();
        let row = Row { item: item_name, index: None };
        // Whether a row refused leaves which routes have a row unknown: a
        // row written bare among others, or a line that names no route.
        let mut unsure = false;
        // The route a fix that writes a line of the rows names.
        let first_route = self.table.as_ref().and_then(|table| table.routes.first()).map_or_else(String::new, |route| route.row.name.text.clone());
        // The route no page line names, which a fix for an `else` among
        // the rows names: the same for each, so worked out once.
        let mut unnamed: Option<Option<String>> = None;
        for node in self.meter.each(body) {
            match node {
                syn::Node::Element(element) if words::TAGS.contains(&element.tag.text.as_str()) => { // unmetered: a fixed list of words
                    // unmetered: moves past each route once in all, which the table charged
                    while !all_covered && free < count && covered.get(free).copied().unwrap_or(true) {
                        free = free.saturating_add(1);
                    }
                    let route = if !all_covered && free < count { free } else { 0 };
                    if let Some(slot) = covered.get_mut(route) {
                        *slot = true;
                    }
                    self.element_row(file, route, element);
                }
                syn::Node::Element(element) if body.len() > 1 => {
                    self.ruled(file, element.tag.span, ids::STACK_ROW, two_fix(item_name, &first_route));
                    all_covered = true;
                }
                syn::Node::Element(element) if count == 1 => {
                    if let Some(slot) = covered.get_mut(0) {
                        *slot = true;
                    }
                    self.stack_row(file, 0, row, element, &mut named);
                }
                syn::Node::Element(element) => {
                    unsure = true;
                    all_covered = true;
                    let shown = element.tag.text.as_str();
                    let routes: Vec<&'a str> = self
                        .table
                        .as_ref()
                        .map(|table| self.meter.each(table.routes.iter()).map(|route| route.row.name.text.as_str()).collect())
                        .unwrap_or_default();
                    let guessed = routes.iter().copied().find(|route| camel(route) == shown).or(routes.first().copied()).unwrap_or_default(); // unmetered: the table's routes
                    let missing = routes.iter().copied().find(|route| *route != guessed).unwrap_or_default(); // unmetered: as above
                    let fix = Remedy::written(
                        Written::RouteNoRowBare,
                        format!(
                            "Write `{} {}` over the row that is there, and `{}` with its component beneath it as a new line under the `{}`.",
                            words::IF,
                            page_condition(item_name, guessed),
                            page_line(item_name, missing),
                            words::FOR
                        ),
                    );
                    self.ruled(file, for_word(span), ids::ROUTE_NO_ROW, fix);
                }
                syn::Node::If { condition, then, otherwise, .. } => {
                    let route = self.if_route(condition, item_name);
                    let route = match route {
                        Some(Ok((route, at))) => self.route_named(file, route, at),
                        // Another field of the entry compared with a
                        // route's name: the edit writes `name` in its place.
                        _ => match other_field(condition, item_name) {
                            Some(field) => {
                                let write = Some(ids::Edit { at: field.span, text: words::ENTRY_NAME.to_string() });
                                let kind = ids::STACK_ROW;
                                self.raise(ids::Raised { write, ..ids::Raised::new(file, field.span, kind, kind.rule.to_string(), kind.remedy()) });
                                unsure = true;
                                None
                            }
                            None => {
                                self.ruled(file, condition.span, ids::STACK_ROW, ids::STACK_ROW.remedy());
                                None
                            }
                        },
                    };
                    if let Some(otherwise) = otherwise {
                        // Which route the `else` shows is unknown: the
                        // fix names one no page line names.
                        unsure = true;
                        if unnamed.is_none() {
                            unnamed = Some(self.unnamed_route(body, item_name));
                        }
                        let fix = match unnamed.clone().flatten() {
                            Some(route) => Remedy::written(
                                Written::StackElse,
                                format!("Write `{}` in place of `{}`, naming the route its component shows.", page_line(item_name, &route), words::ELSE),
                            ),
                            None => ids::STACK_ROW.remedy(),
                        };
                        self.ruled(file, otherwise.span, ids::STACK_ROW, fix);
                    }
                    let Some(route) = route else { continue };
                    if all_covered || covered.get(route).copied().unwrap_or(true) {
                        self.ruled(file, condition.span, ids::STACK_ROW, two_fix(item_name, &first_route));
                        continue;
                    }
                    if let Some(slot) = covered.get_mut(route) {
                        *slot = true;
                    }
                    self.case_row(file, route, row, then, item_name, condition.span, &mut named);
                }
                syn::Node::IfCase { span, .. } => self.ruled(file, *span, ids::STACK_ROW, ids::STACK_ROW.remedy()),
                syn::Node::For { span, .. } => self.ruled(file, for_word(*span), ids::STACK_ROW, ids::STACK_ROW.remedy()),
                syn::Node::Match { value, cases, chooser, .. } => {
                    // A `match` of the entry's route: its rows are not
                    // asked again for a route left out.
                    if self.stack_match(file, value, cases, chooser, row, body.len() == 1, &mut named) {
                        all_covered = true;
                    } else {
                        self.ruled(file, node_span(node), ids::STACK_ROW, ids::STACK_ROW.remedy());
                    }
                }
            }
        }
        if !unsure && !all_covered {
            for route in self.meter.each(0..count) {
                if covered.get(route).copied().unwrap_or(true) {
                    continue;
                }
                let name = self.table.as_ref().and_then(|table| table.routes.get(route)).map_or("", |route| route.row.name.text.as_str());
                let fix = Remedy::written(
                    Written::RouteNoRowCase,
                    format!(
                        "Add `{}` beneath the `{}`, with the component it shows beneath it; or remove `{name}` from `{}`.",
                        page_line(item_name, name),
                        words::FOR,
                        words::ROUTES
                    ),
                );
                self.ruled(file, for_word(span), ids::ROUTE_NO_ROW, fix);
            }
        }
        self.rows_done();
    }

    /// A `match` among the stack's rows on the entry's `name` or `id`
    /// (`row`'s item): refused (`match.subject`), as a `match` takes a value
    /// that may be `none` and each page of the stack is a line of its own,
    /// `if e.name == "paywall"`, with its component beneath it. Each case
    /// that names a route of the table, once, is checked as the line that
    /// takes its place would be. The edit that writes those lines is given
    /// when the `match` is on `name`, the one line beneath the `for`
    /// (`alone`), read whole, and its cases name every route once, each
    /// with one use of a component beneath it, refused nothing. Whether it
    /// was such a `match`: any other is refused by the caller as a row.
    #[allow(clippy::too_many_arguments)]
    fn stack_match(
        &mut self,
        file: usize,
        value: &'a syn::Expr,
        cases: &'a [syn::NodeCase],
        chooser: &'a syn::Chooser,
        row: Row<'a>,
        alone: bool,
        named: &mut Named<'a>,
    ) -> bool {
        use words::{CASE, ENTRY_ID, ENTRY_NAME, FOR, MATCH, NONE};
        let item = row.item;
        let field = match &value.kind {
            syn::ExprKind::Field { of, name, optional: false } if matches!(&of.kind, syn::ExprKind::Name(of) if of == item) => name.text.as_str(),
            _ => return false,
        };
        let ty = match field {
            ENTRY_NAME => Ty::Text,
            ENTRY_ID => Ty::Number,
            _ => return false,
        };
        let count = self.table.as_ref().map_or(0, |table| table.routes.len());
        // The routes the cases name, each once: as many as the cases, which
        // the loop charges, and never one for each route of the table, as
        // the rows may hold many such `match` lines.
        let mut covered: HashSet<usize> = HashSet::new();
        let mut every = field == ENTRY_NAME && alone && chooser.whole;
        for case in self.meter.each(cases) {
            let route = match &case.pattern {
                syn::Pattern::Name(name) => self.table.as_ref().and_then(|table| table.by_name.get(name.as_str()).copied()),
                _ => None,
            };
            let Some(route) = route.filter(|route| covered.insert(*route)) else {
                every = false;
                continue;
            };
            every &= matches!(case.nodes.as_slice(), [syn::Node::Element(element)] if !words::TAGS.contains(&element.tag.text.as_str())); // unmetered: a fixed list of words
            let before = self.refusals.len();
            self.case_row(file, route, row, &case.nodes, item, case.at, named);
            every &= self.refusals.len() == before;
        }
        every &= covered.len() == count && super::expr::offers_whole_edit(chooser, &ty);
        let subject = if chooser.subject.is_empty() { format!("{item}.{field}") } else { chooser.subject.clone() };
        let shown = self.show(&ty);
        let message = format!("a `{MATCH}` takes a value that may be `{NONE}`, and `{subject}` is {} `{shown}`", super::article(&shown));
        // The route the fix names: the first case's, when it names one, as
        // written, or the table's first.
        let first = chooser.cases.first().filter(|case| self.table.as_ref().is_some_and(|table| table.by_name.contains_key(case.pattern.as_str())));
        let fix = match first {
            Some(case) => {
                let written = if case.word { format!("{CASE} {}", case.pattern) } else { case.pattern.clone() };
                format!(
                    "Write each page as its own line beneath the `{FOR}`: `{}` in place of `{written}`, with its component beneath it, and remove `{MATCH} {subject}`.",
                    page_line(item, &case.pattern)
                )
            }
            None => {
                let route = self.table.as_ref().and_then(|table| table.routes.first()).map_or("", |route| route.row.name.text.as_str());
                format!("Write each page as its own line beneath the `{FOR}`: `{}` with its component beneath it, and remove `{MATCH} {subject}`.", page_line(item, route))
            }
        };
        // The lines it writes: at most what a choice from every case holds,
        // and the entry's name in each, charged before they are built.
        let bytes = chooser.chain_bytes().saturating_add(chooser.cases.len().saturating_mul(item.len()));
        let source = self.files.get(file).map_or("", |info| info.text);
        let write = (every && self.meter.room(bytes) && self.meter.charge(bytes)).then(|| chooser.pages_edit(source, item)).flatten();
        let fix = Remedy::written(Written::StackMatch, fix);
        self.raise(ids::Raised { write, ..ids::Raised::new(file, value.span, ids::MATCH_SUBJECT, message, fix) });
        true
    }

    /// The first route of the table that no `if` line among the stack's
    /// rows, `body`, names: the names gathered once, each looked up once
    /// for each route.
    fn unnamed_route(&self, body: &'a [syn::Node], item: &str) -> Option<String> {
        let mut named: HashSet<&str> = HashSet::new();
        for node in self.meter.each(body) {
            if let syn::Node::If { condition, .. } = node
                && let Some(Ok((route, _))) = self.if_route(condition, item)
            {
                named.insert(route);
            }
        }
        let table = self.table.as_ref()?;
        let route = self.meter.each(table.routes.iter()).find(|route| !named.contains(route.row.name.text.as_str()))?;
        Some(route.row.name.text.clone())
    }

    /// The route an `if` over the stack's rows names, `e.name == "detail"`,
    /// and where its name is written. `Some(Err(()))` for a condition of
    /// another form.
    fn if_route(&self, condition: &'a syn::Expr, item: &str) -> Option<Result<(&'a str, Span), ()>> {
        let syn::ExprKind::Binary { operator: syn::Operator::Equal, left, right } = &condition.kind else { return Some(Err(())) };
        let named = |name: &'a syn::Expr, text: &'a syn::Expr| match &text.kind {
            syn::ExprKind::Text(route) if item_field(name, item, words::ENTRY_NAME) => Some((route.as_str(), quoted(text.span, route))),
            _ => None,
        };
        Some(named(left, right).or_else(|| named(right, left)).ok_or(()))
    }

    /// The lines under a `case` or an `if` of the stack's rows: one use of
    /// a component, the route's row. With none, the `case` or the `if`'s
    /// condition (`at`) is refused.
    #[allow(clippy::too_many_arguments)]
    fn case_row(&mut self, file: usize, route: usize, row: Row<'a>, nodes: &'a [syn::Node], item: &str, at: Span, named: &mut Named<'a>) {
        match nodes {
            [syn::Node::Element(element)] if !words::TAGS.contains(&element.tag.text.as_str()) => self.stack_row(file, route, row, element, named), // unmetered: a fixed list of words
            [syn::Node::Element(element)] => self.element_row(file, route, element),
            [_, second, ..] => {
                let name = self.table.as_ref().and_then(|table| table.routes.get(route)).map_or_else(String::new, |route| route.row.name.text.clone());
                self.ruled(file, node_span(second), ids::STACK_ROW, two_fix(item, &name));
            }
            [node] => self.ruled(file, node_span(node), ids::STACK_ROW, ids::STACK_ROW.remedy()),
            [] => self.ruled(file, at, ids::STACK_ROW, ids::STACK_ROW.remedy()),
        }
    }

    /// A row of the stack written as an element, which a component is
    /// made for (`stack.row`).
    fn element_row(&mut self, file: usize, route: usize, element: &'a syn::Element) {
        let component = camel(self.table.as_ref().and_then(|table| table.routes.get(route)).map_or("", |route| route.row.name.text.as_str()));
        let fix = Remedy::written(
            Written::StackRowElement,
            format!("Write a component for it, `{} {component}` with this view, and use it as the row: `{component}()`.", words::COMPONENT),
        );
        self.ruled(file, element.tag.span, ids::STACK_ROW, fix);
    }

    /// One row of the stack: the use of a component that shows `route`, in
    /// the root's context with the entry in reach, and the words that say
    /// how it is presented.
    fn stack_row(&mut self, file: usize, route: usize, row: Row<'a>, element: &'a syn::Element, named: &mut Named<'a>) {
        let root = self.root;
        let Some(used) = self.component_named(root, element, true, false, named) else { return };
        let mut cx = self.cx(Site::Component(root)).with_row(row, Ty::Entry);
        cx.entry_route = Some(route);
        self.row_words = Some(RowWords::default());
        let decl = self.use_of(cx, used, element, false, named);
        let row_words = self.row_words.take().unwrap_or_default();
        let Some(decl) = decl else { return };
        let shown = element.tag.text.as_str();
        let route_name = self.table.as_ref().and_then(|table| table.routes.get(route)).map_or("", |route| route.row.name.text.as_str());
        // The words of the row read in the root, as the row is.
        let mut words_cx = self.cx(Site::Component(root)).with_row(row, Ty::Entry);
        words_cx.entry_route = Some(route);
        let presentation = match row_words.presentation {
            None => Some(Presentation::Push),
            Some((_, value, _)) => match self.attribute_word(file, Some(&mut words_cx), words::PRESENTATION_WORDS, value) {
                Ok(words::PUSH) => Some(Presentation::Push),
                Ok(words::SHEET) => Some(Presentation::Sheet),
                Ok(words::COVER) => Some(Presentation::Cover),
                Ok(words::FADE) => Some(Presentation::Fade),
                Ok(words::NONE) => Some(Presentation::None),
                // The last of its words.
                Ok(_) => Some(Presentation::Custom),
                Err(NoWord::Refused) => None,
                Err(NoWord::WorkedOut) => {
                    let fix = Remedy::written(
                        Written::RowFixedPresentation,
                        format!(
                            "Give each arrival its own route that shows the same component: `{route_name}_sheet \"/{route_name}/sheet\"` and `{route_name}_cover \"/{route_name}/cover\"` in `{}`, each with its row, `{shown}(…) {}` and `{shown}(…) {}`. The action pushes the one it wants.",
                            words::ROUTES,
                            words::PRESENTATION_WORDS.written(words::SHEET),
                            words::PRESENTATION_WORDS.written(words::COVER)
                        ),
                    );
                    self.ruled(file, value.span, ids::ROW_FIXED, fix);
                    None
                }
            },
        };
        let Some(presentation) = presentation else { return };
        let sheet = presentation == Presentation::Sheet;
        let mut detents = Vec::new();
        let mut refused = false;
        if let Some((name, value, _)) = row_words.detent {
            if !sheet {
                self.ruled(file, name.span, ids::DETENT_PLACE, ids::DETENT_PLACE.remedy());
                refused = true;
            } else {
                match self.detents(file, &mut words_cx, value) {
                    Ok(found) if found.len() > MAX_DETENTS as usize => {
                        self.ruled(file, value.span, ids::LIMIT_PLAN, ids::LIMIT_PLAN.remedy());
                        refused = true;
                    }
                    Ok(found) => detents = found,
                    Err(NoWord::Refused) => refused = true,
                    Err(NoWord::WorkedOut) => {
                        let fix = Remedy::written(
                            Written::RowFixedDetent,
                            format!(
                                "Write the heights: `{}=\"{} {}\"`. For a sheet that rests at different heights at different times, give each its own route that shows the same component.",
                                words::DETENT,
                                words::MEDIUM,
                                words::LARGE
                            ),
                        );
                        self.ruled(file, value.span, ids::ROW_FIXED, fix);
                        refused = true;
                    }
                }
            }
        }
        let mut swipe = SwipeDecl::Unsaid;
        let mut swipe_at = None;
        let is_in_scene_timed = matches!(presentation, Presentation::Custom | Presentation::Fade);
        if let Some((name, value, _)) = row_words.swipe {
            if matches!(presentation, Presentation::Cover | Presentation::None) {
                self.ruled(file, name.span, ids::SWIPE_PLACE, ids::SWIPE_PLACE.remedy());
                refused = true;
            } else {
                match &value.kind {
                    syn::ExprKind::Name(word) if word == words::NONE => swipe = SwipeDecl::None,
                    syn::ExprKind::None => swipe = SwipeDecl::None,
                    syn::ExprKind::Text(raw) => {
                        self.meter.charge(raw.len());
                        let tokens: Vec<&str> = raw.split_whitespace().collect(); // unmetered: charged above
                        if is_in_scene_timed {
                            match tokens.as_slice() {
                                [id] => {
                                    swipe = SwipeDecl::Control {
                                        id: (*id).to_owned(),
                                        mode: primer_plan::SwipeMode::ContentLeft,
                                    };
                                    swipe_at = Some(value.span);
                                }
                                [id, mode_word] => {
                                    let mode = match *mode_word {
                                        words::SWIPE_CONTENT_LEFT => Some(primer_plan::SwipeMode::ContentLeft),
                                        words::SWIPE_EDGE_LEFT => Some(primer_plan::SwipeMode::EdgeLeft),
                                        words::SWIPE_DOWN => Some(primer_plan::SwipeMode::Down),
                                        _ => None,
                                    };
                                    if let Some(mode) = mode {
                                        swipe = SwipeDecl::Control { id: (*id).to_owned(), mode };
                                        swipe_at = Some(value.span);
                                    } else {
                                        let message = format!(
                                            "`{mode_word}` is not a swipe mode: write `\"{id}\"`, `\"{id} {}\"`, `\"{id} {}\"`, or `\"{id} {}\"`",
                                            words::SWIPE_CONTENT_LEFT,
                                            words::SWIPE_EDGE_LEFT,
                                            words::SWIPE_DOWN
                                        );
                                        self.refuse(file, value.span, ids::ROW_FIXED, message, ids::ROW_FIXED.remedy());
                                        refused = true;
                                    }
                                }
                                _ => {
                                    let message = format!(
                                        "`{}=` on a `\"{}\"` or `\"{}\"` row takes a control id and optional mode (`{}`, `{}`, or `{}`)",
                                        words::SWIPE,
                                        words::CUSTOM,
                                        words::FADE,
                                        words::SWIPE_CONTENT_LEFT,
                                        words::SWIPE_EDGE_LEFT,
                                        words::SWIPE_DOWN
                                    );
                                    self.refuse(file, value.span, ids::ROW_FIXED, message, ids::ROW_FIXED.remedy());
                                    refused = true;
                                }
                            }
                        } else {
                            swipe = SwipeDecl::Control {
                                id: raw.clone(),
                                mode: primer_plan::SwipeMode::ContentLeft,
                            };
                            swipe_at = Some(value.span);
                        }
                    }
                    other => {
                        let id = match other {
                            syn::ExprKind::Name(word) => word.as_str(),
                            _ => "close",
                        };
                        let fix = Remedy::written(
                            Written::RowFixedSwipe,
                            format!(
                                "Write the control's `{}`, `{}=\"{id}\"`, or `{}={}`. While the control is disabled, the swipe does nothing.",
                                words::ID,
                                words::SWIPE,
                                words::SWIPE,
                                words::NONE
                            ),
                        );
                        self.ruled(file, value.span, ids::ROW_FIXED, fix);
                        refused = true;
                    }
                }
            }
        }
        if sheet && row_words.swipe.is_none() {
            let at = row_words.presentation.map_or(element.tag.span, |(_, _, span)| span);
            let fix = match self.closing_control(used, &decl.fills) {
                Some(id) => Remedy::written(
                    Written::SwipeMissing,
                    format!(
                        "Write `{}=\"{id}\"`, the `{}` of the control whose `{}` closes it; or `{}={}`.",
                        words::SWIPE,
                        words::ID,
                        words::PRESS,
                        words::SWIPE,
                        words::NONE
                    ),
                ),
                None => ids::SWIPE_MISSING.remedy(),
            };
            self.ruled(file, at, ids::SWIPE_MISSING, fix);
            refused = true;
        }
        let mut timing = None;
        if let Some((name, value, _)) = row_words.presentation_timing {
            if !is_in_scene_timed {
                self.ruled(file, name.span, ids::PRESENTATION_TIMING_PLACE, ids::PRESENTATION_TIMING_PLACE.remedy());
                refused = true;
            } else {
                match &value.kind {
                    syn::ExprKind::Text(written) => match self.parse_presentation_timing(file, written, value.span) {
                        Some(parsed) => timing = Some(parsed),
                        None => refused = true,
                    },
                    _ => {
                        let message = format!(
                            "`{}=` must be quoted literal text, such as `\"380ms -primer-spring(0.2)\"`",
                            words::PRESENTATION_TIMING
                        );
                        self.refuse(file, value.span, ids::ROW_FIXED, message, ids::ROW_FIXED.remedy());
                        refused = true;
                    }
                }
            }
        }
        let mut presentationend = None;
        if let Some((_, value, _)) = row_words.presentationend {
            if let Some(press) = self.press(root, value) {
                match press {
                    Press::Action { action, arguments, .. } if arguments.is_empty() => {
                        presentationend = Some(action);
                    }
                    _ => {
                        let message = format!("`{}=` takes a zero-argument action of the root component", words::PRESENTATIONEND);
                        self.refuse(file, value.span, ids::VIEW_EVENT, message, ids::VIEW_EVENT.remedy());
                        refused = true;
                    }
                }
            } else {
                refused = true;
            }
        }
        if refused {
            return;
        }
        let presentation_at = row_words.presentation.map(|(_, value, _)| value.span);
        let shown = RowShown {
            component: used,
            presentation,
            presentation_at,
            detents,
            swipe,
            swipe_at,
            presentationend,
            timing,
            fills: decl.fills,
        };
        if let Some(slot) = self.table.as_mut().and_then(|table| table.rows.get_mut(route)) {
            *slot = Some(shown);
        }
    }

    /// The heights `detent=` gives, read at `cx`: a number of points
    /// written bare, or quoted text of one or more heights apart, each a
    /// word of [`words::DETENT_WORDS`], a number of points or a percent. A
    /// word or a percent written bare is refused with the edit that quotes
    /// it (`value.unquoted`), and a height that is none of them is refused
    /// (`enum.not_member`). Any other value is worked out, for the row to
    /// refuse.
    fn detents(&mut self, file: usize, cx: &mut Cx<'a>, value: &'a syn::Expr) -> Result<Vec<Detent>, NoWord> {
        let worded = words::DETENT_WORDS;
        match &value.kind {
            syn::ExprKind::Number(number) => detent_word(&number.to_string()).map(|detent| vec![detent]).ok_or(NoWord::WorkedOut),
            syn::ExprKind::Percent(percent) => {
                let written = format!("{percent}%");
                if detent_word(&written).is_some() {
                    self.attribute_unquoted(file, value.span, worded, &written, &written);
                } else {
                    self.attribute_not_member(file, value.span, worded, NotMember::Bare(&written), None, false);
                }
                Err(NoWord::Refused)
            }
            syn::ExprKind::Binary { operator: syn::Operator::Subtract, left, right } if is_name(left, "fit") && is_name(right, "content") => {
                let written = self.written_at(file, value.span).unwrap_or(words::FIT_CONTENT);
                self.attribute_unquoted(file, value.span, worded, words::FIT_CONTENT, written);
                Err(NoWord::Refused)
            }
            syn::ExprKind::Text(text) => {
                self.meter.charge(text.len());
                let heights: Vec<&str> = text.split_whitespace().collect(); // unmetered: charged above
                let mut found = Vec::new();
                for height in self.meter.each(&heights) {
                    match detent_word(height) {
                        Some(detent) => found.push(detent),
                        None => {
                            self.attribute_not_member(file, value.span, worded, NotMember::Quoted(height), None, heights.len() == 1);
                            return Err(NoWord::Refused);
                        }
                    }
                }
                if found.is_empty() {
                    self.attribute_not_member(file, value.span, worded, NotMember::Quoted(text), None, true);
                    return Err(NoWord::Refused);
                }
                Ok(found)
            }
            syn::ExprKind::Name(_) => {
                let word = self.attribute_word(file, Some(cx), worded, value)?;
                detent_word(word).map(|detent| vec![detent]).ok_or(NoWord::WorkedOut)
            }
            _ => Err(NoWord::WorkedOut),
        }
    }

    /// The `id` of the one control of `component` whose `press` runs an
    /// action prop the row fills with an action that only pops the stack or
    /// ends the Experience.
    fn closing_control(&self, component: usize, fills: &[Fill]) -> Option<String> {
        let mut found = Vec::new();
        let view = self.components.get(component).map(|info| info.view.as_slice()).unwrap_or_default();
        self.controls(view, &mut |id, press| {
            if let Some(Press::Prop { prop, .. }) = press
                && fills.get(*prop).is_some_and(|fill| self.only_pops(fill))
            {
                found.push(id.to_string());
            }
        });
        match found.as_slice() {
            [one] => Some(one.clone()),
            _ => None,
        }
    }

    /// Whether what a row hands an action prop only pops the stack or ends
    /// the Experience.
    fn only_pops(&self, fill: &Fill) -> bool {
        let Some(router) = self.table.as_ref().and_then(|table| table.state) else { return false };
        match fill {
            Fill::Request { request: Request::Exit, .. } => true,
            Fill::Action { action, leading, .. } if leading.is_empty() => {
                let steps = self.components.get(self.root).and_then(|info| info.actions.get(*action)).map(|work| work.steps.as_slice()).unwrap_or_default();
                !steps.is_empty()
                    && self.meter.each(steps.iter()).all(|step| match step {
                        Step::Request { request: Request::Exit, .. } => true,
                        Step::Assign { state, value, .. } => {
                            *state == router
                                && matches!(
                                    &value.kind,
                                    ExprKind::Call(out::Call::Router(RouterCall::Change { change: Change::Back | Change::Empty, .. }))
                                )
                        }
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    /// Each element of a view that has an `id`, with its `press`.
    fn controls(&self, nodes: &[ViewNode], visit: &mut dyn FnMut(&str, Option<&Press>)) {
        for node in self.meter.each(nodes) {
            self.controls_of(node, visit);
        }
    }

    fn controls_of(&self, node: &ViewNode, visit: &mut dyn FnMut(&str, Option<&Press>)) {
        match node {
            ViewNode::Element(element) => {
                if let Some(id) = &element.id {
                    visit(&id.text, element.press.as_ref());
                }
                self.controls(&element.children, visit);
            }
            ViewNode::If { then, otherwise, .. } => {
                self.controls_of(then, visit);
                if let Some(otherwise) = otherwise {
                    self.controls_of(otherwise, visit);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in self.meter.each(cases) {
                    self.controls_of(&case.shows, visit);
                }
            }
            ViewNode::Use(used) => {
                for child in self.meter.each(&used.children) {
                    self.controls_of(child, visit);
                }
            }
            ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }

    /// Once every row is checked: the root's routes are the rows'
    /// components, the router is assembled when every route has a row, and
    /// each sheet's or push's `swipe=` is checked against the controls of
    /// the row's own component (`swipe.unknown_control`).
    fn rows_done(&mut self) {
        let root = self.root;
        let Some(table) = self.table.as_ref() else { return };
        let rows = table.rows.clone();
        let components: Vec<Option<usize>> = self.meter.each(rows.iter()).map(|row| row.as_ref().map(|row| row.component)).collect();
        // A component a row presents is a page, and a page is not
        // carried: its `transferable` is refused once, where it is written.
        let mut pages: Vec<usize> = Vec::new();
        for component in self.meter.each(components.iter().flatten()) {
            self.meter.charge(pages.len());
            if pages.contains(component) { // unmetered: charged above
                continue;
            }
            pages.push(*component);
            let Some(info) = self.components.get(*component) else { continue };
            if let Some(at) = info.syntax.transferable {
                let file = info.file;
                self.ruled(file, at, ids::TRANSFERABLE_PAGE, ids::TRANSFERABLE_PAGE.remedy());
            }
        }
        if let Some(info) = self.components.get_mut(root) {
            info.route_components = components;
        }
        for row in self.meter.each(rows.iter().flatten()) {
            if let (SwipeDecl::Control { id, .. }, Some(at)) = (&row.swipe, row.swipe_at) {
                self.swipe_control(row, id, at);
            }
        }
        let Some(table) = self.table.as_ref() else { return };
        if rows.iter().any(Option::is_none) { // unmetered: charged above
            return;
        }
        let routes = self
            .meter
            .each(table.routes.iter().zip(rows))
            .filter_map(|(route, row)| {
                let row = row?;
                Some(StackRouteDecl {
                    span: route.row.span,
                    name: route.row.name.clone(),
                    path: route.row.path.text.clone(),
                    params: route.params.iter().map(|param| (*param).to_string()).collect(), // unmetered: at most MAX_ROUTE_PARAMS
                    component: ComponentId(row.component),
                    presentation: row.presentation,
                    presentation_at: row.presentation_at,
                    detents: row.detents,
                    swipe: row.swipe,
                    presentationend: row.presentationend,
                    timing: row.timing,
                    fills: row.fills,
                    surface: route.row.surface,
                    parent: route.parent,
                    parent_fills: route.parent_fills.clone(),
                })
            })
            .collect();
        let Some(state) = table.state else { return };
        let decl = RouterDecl { span: table.syntax.span, name: table.syntax.name.clone(), state, routes, notfound: table.notfound };
        if let Some(info) = self.components.get_mut(root) {
            info.router = Some(decl);
        }
    }

    /// A sheet's or a push's `swipe="id"`: the row's own component has a
    /// control of that `id` with a `press`. Any other page showing when the
    /// swipe comes is not checked: where it has no such control, the
    /// machine closes the sheet or pops the page itself.
    fn swipe_control(&mut self, row: &RowShown, id: &str, at: Span) {
        let file = self.table.as_ref().map_or(0, |table| table.file);
        let name_of = |checker: &Self, component: usize| checker.components.get(component).map_or(String::new(), |info| info.syntax.name.text.clone());
        let own = name_of(self, row.component);
        // A line the reader refused in the row's component may be its
        // control.
        if self.incomplete_component(row.component) {
            return;
        }
        match self.control_of(row.component, id) {
            Some(true) => {}
            // A `press` already refused leaves the control without one;
            // that refusal says what to fix.
            Some(false) if self.refused_inside(row.component) => {}
            Some(false) => {
                let fix = Remedy::written(Written::SwipeUnknownPress, format!("Give `{id}` in `{own}` a `{}`.", words::PRESS));
                self.ruled(file, at, ids::SWIPE_UNKNOWN_CONTROL, fix);
            }
            None => {
                let mut controls = Vec::new();
                let view = self.components.get(row.component).map(|info| info.view.as_slice()).unwrap_or_default();
                self.controls(view, &mut |control, press| {
                    if press.is_some() {
                        controls.push(format!("`{control}`"));
                    }
                });
                let fix = if controls.is_empty() {
                    ids::SWIPE_UNKNOWN_CONTROL.remedy()
                } else {
                    Remedy::written(
                        Written::SwipeUnknownOwn,
                        format!(
                            "`{own}` has these controls: {}. Write one of them, or give the button that closes it `{}=\"{id}\"`.",
                            controls.join(", "),
                            words::ID
                        ),
                    )
                };
                self.ruled(file, at, ids::SWIPE_UNKNOWN_CONTROL, fix);
            }
        }
    }

    /// Whether the checker has already refused something inside
    /// `component`'s block.
    fn refused_inside(&self, component: usize) -> bool {
        let Some(info) = self.components.get(component) else { return false };
        let span = info.syntax.span;
        self.meter.each(&self.refusals).any(|raised| raised.file == info.file && span.start <= raised.at.start && raised.at.end <= span.end)
    }

    /// Whether `component`'s view has an element of this `id`, and whether
    /// it has a `press`.
    fn control_of(&self, component: usize, id: &str) -> Option<bool> {
        let mut found = None;
        let view = self.components.get(component).map(|info| info.view.as_slice()).unwrap_or_default();
        self.controls(view, &mut |control, press| {
            if control == id && found.is_none() {
                found = Some(press.is_some());
            }
        });
        found
    }

    /// `swipe`, a step of a test: a sheet of this program can be swiped
    /// (`test.swipe_no_sheet`).
    pub(super) fn swipe_step(&mut self, file: usize, at: Span) -> bool {
        let rows = self.table.as_ref().map(|table| table.rows.as_slice()).unwrap_or_default();
        let sheets: Vec<&SwipeDecl> = self.meter.each(rows.iter().flatten()).filter(|row| row.presentation == Presentation::Sheet).map(|row| &row.swipe).collect();
        if sheets.iter().any(|swipe| matches!(swipe, SwipeDecl::Control { .. })) { // unmetered: charged above
            return true;
        }
        let fix = if sheets.is_empty() {
            ids::TEST_SWIPE_NO_SHEET.remedy()
        } else {
            Remedy::written(
                Written::SwipeAllNone,
                format!(
                    "Write `{}=\"close\"` on the row of the sheet this test swipes, naming the control that closes it; or remove the step.",
                    words::SWIPE
                ),
            )
        };
        self.ruled(file, at, ids::TEST_SWIPE_NO_SHEET, fix);
        false
    }

    /// `pull sheet by <x> <y>`, a step of a test or take: at least one
    /// route row of this program can present a sheet
    /// (`step.pull_no_sheet`).
    pub(super) fn pull_sheet_step(&mut self, file: usize, at: Span) -> bool {
        let rows = self.table.as_ref().map(|table| table.rows.as_slice()).unwrap_or_default();
        if self.meter.each(rows.iter().flatten()).any(|row| row.presentation == Presentation::Sheet) {
            return true;
        }
        self.ruled(file, at, ids::STEP_PULL_NO_SHEET, ids::STEP_PULL_NO_SHEET.remedy());
        false
    }

    /// `expect route x` in a table program: a route of the table.
    pub(super) fn expected_entry(&mut self, file: usize, route: &'a syn::Name) -> Option<usize> {
        self.route_named(file, &route.text, route.span)
    }

    /// Parses `presentation-timing="<enter>"` or `"<enter> / <exit>"`.
    fn parse_presentation_timing(
        &mut self,
        file: usize,
        written: &str,
        span: Span,
    ) -> Option<primer_plan::PresentationTiming> {
        self.meter.charge(written.len());
        let halves: Vec<&str> = written.split('/').collect(); // unmetered: charged above
        match halves.as_slice() {
            [single] => {
                let half = self.parse_presentation_timing_half(file, single.trim(), span)?;
                Some(primer_plan::PresentationTiming::symmetric(half))
            }
            [enter_str, exit_str] => {
                let enter = self.parse_presentation_timing_half(file, enter_str.trim(), span)?;
                let exit = self.parse_presentation_timing_half(file, exit_str.trim(), span)?;
                Some(primer_plan::PresentationTiming { enter, exit })
            }
            _ => {
                let message = format!(
                    "`{}=` takes one timing spec or two separated by `/` (`enter / exit`)",
                    words::PRESENTATION_TIMING
                );
                self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                None
            }
        }
    }

    /// Parses one half of `presentation-timing=`:
    /// - `<duration>` (`> 0`) + optional CSS cubic/linear curve or `-primer-spring(bounce)`
    /// - `-primer-spring(stiffness, damping, mass)` with no explicit duration
    fn parse_presentation_timing_half(
        &mut self,
        file: usize,
        text: &str,
        span: Span,
    ) -> Option<primer_plan::TimingHalf> {
        use super::motion::{SpringSpec, parse_spring, read_curve, spring_physics_rest_ms, time};
        use crate::checked::Curve;
        use primer_plan::{DEFAULT_PRESENTATION_CURVE, TimingCurve, TimingHalf};

        if text.is_empty() {
            let message = format!("`{}=` cannot have an empty timing half", words::PRESENTATION_TIMING);
            self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
            return None;
        }
        // Split tokens outside parentheses so `cubic-bezier(0.2, 0, 0, 1)` and `-primer-spring(320, 28, 1)` stay one token.
        let mut tokens: Vec<&str> = Vec::new();
        let mut depth = 0usize;
        let mut start: Option<usize> = None;
        for (byte, ch) in text.char_indices() { // unmetered: charged by caller
            if ch.is_whitespace() && depth == 0 {
                if let Some(s) = start.take() {
                    if let Some(tok) = text.get(s..byte) {
                        tokens.push(tok);
                    }
                }
            } else {
                if ch == '(' {
                    depth = depth.saturating_add(1);
                } else if ch == ')' {
                    depth = depth.saturating_sub(1);
                }
                if start.is_none() {
                    start = Some(byte);
                }
            }
        }
        if let Some(s) = start
            && let Some(tok) = text.get(s..)
        {
            tokens.push(tok);
        }

        let mut duration_ms: Option<u32> = None;
        let mut curve: Option<TimingCurve> = None;
        let mut bounce_val: Option<f32> = None;
        let mut physics_val: Option<(f32, f32, f32)> = None;

        for tok in tokens {
            let lower = tok.to_ascii_lowercase();
            if let Some(ms) = time(tok) {
                if duration_ms.is_some() {
                    let message = format!("`{}=` writes two durations in one half", words::PRESENTATION_TIMING);
                    self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                    return None;
                }
                if !ms.is_finite() || ms <= 0.0 || ms > f64::from(u32::MAX) {
                    let message = format!("`{tok}` is not a valid presentation duration: write a positive time such as `320ms`");
                    self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                    return None;
                }
                let rounded = ms.round() as u32;
                if rounded == 0 {
                    let message = format!("`{tok}` rounds to `0ms`: write a positive duration");
                    self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                    return None;
                }
                duration_ms = Some(rounded);
            } else if lower.starts_with(words::SPRING) {
                if curve.is_some() || bounce_val.is_some() || physics_val.is_some() {
                    let message = format!("`{}=` writes two curves in one half", words::PRESENTATION_TIMING);
                    self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                    return None;
                }
                match parse_spring(tok) {
                    Ok(SpringSpec::Bounce(b)) => bounce_val = Some(b),
                    Ok(SpringSpec::Physics { stiffness, damping, mass }) => physics_val = Some((stiffness, damping, mass)),
                    Err(message) => {
                        self.meter.charge(message.len());
                        self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                        return None;
                    }
                }
            } else if lower == "step-start" || lower == "step-end" || lower.starts_with("steps(") || lower.starts_with("linear(") {
                let message = format!(
                    "`{tok}` is not supported on `{}=`: use a smooth CSS curve (`ease-out`, `cubic-bezier(...)`) or `{}(...)`",
                    words::PRESENTATION_TIMING,
                    words::SPRING
                );
                self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                return None;
            } else if let Some(parsed_curve) = read_curve(tok) {
                if curve.is_some() || bounce_val.is_some() || physics_val.is_some() {
                    let message = format!("`{}=` writes two curves in one half", words::PRESENTATION_TIMING);
                    self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                    return None;
                }
                match parsed_curve {
                    Curve::Linear => curve = Some(TimingCurve::CubicBezier([0.0, 0.0, 1.0, 1.0])),
                    Curve::Cubic { x1, y1, x2, y2 } => curve = Some(TimingCurve::CubicBezier([x1, y1, x2, y2])),
                    Curve::Hold | Curve::SpringBounce(_) => {
                        let message = format!("`{tok}` is not a smooth presentation curve");
                        self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                        return None;
                    }
                }
            } else {
                let message = format!("`{tok}` is not a valid `{}=` token", words::PRESENTATION_TIMING);
                self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                return None;
            }
        }

        if let Some((stiffness, damping, mass)) = physics_val {
            if duration_ms.is_some() {
                let message = format!(
                    "3-argument `{}(stiffness, damping, mass)` runs until rest and cannot be paired with an explicit duration",
                    words::SPRING
                );
                self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
                return None;
            }
            let rest_ms = spring_physics_rest_ms(stiffness, damping, mass);
            return Some(TimingHalf {
                duration_ms: rest_ms,
                curve: TimingCurve::SpringPhysics { stiffness, damping, mass },
            });
        }

        let Some(dur) = duration_ms else {
            let message = format!(
                "`{}=` requires a positive duration (such as `\"320ms ease-out\"`) or a 3-argument `{}(stiffness, damping, mass)`",
                words::PRESENTATION_TIMING,
                words::SPRING
            );
            self.refuse(file, span, ids::PRESENTATION_TIMING_VALUE, message, ids::PRESENTATION_TIMING_VALUE.remedy());
            return None;
        };

        let final_curve = if let Some(bounce) = bounce_val {
            TimingCurve::SpringBounce { duration_ms: dur, bounce }
        } else {
            curve.unwrap_or(TimingCurve::CubicBezier(DEFAULT_PRESENTATION_CURVE))
        };

        Some(TimingHalf {
            duration_ms: dur,
            curve: final_curve,
        })
    }
}

/// The `for` over the stack, as written.
struct StackFor<'a> {
    file: usize,
    span: Span,
    item: &'a syn::Name,
    index: Option<&'a syn::Name>,
    list: &'a syn::Expr,
    attributes: &'a [syn::Attribute],
    body: &'a [syn::Node],
}

/// The `stack.row` fix for a row that shows more than one component.
fn two_fix(item: &str, route: &str) -> Remedy {
    Remedy::written(
        Written::StackRowTwo,
        format!(
            "Give each route its own line: `{}` beneath the `{}`, with one component beneath it, and another for each route.",
            page_line(item, route),
            words::FOR
        ),
    )
}

/// The condition of the line of the stack's rows that shows `route`,
/// whose entry is `item`: `e.name == "paywall"`.
fn page_condition(item: &str, route: &str) -> String {
    format!("{item}.{} {} \"{route}\"", words::ENTRY_NAME, words::spelled(syn::Operator::Equal))
}

/// The line of the stack's rows that shows `route`: `if e.name ==
/// "paywall"`.
fn page_line(item: &str, route: &str) -> String {
    format!("{} {}", words::IF, page_condition(item, route))
}
