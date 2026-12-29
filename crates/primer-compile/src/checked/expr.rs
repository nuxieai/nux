//! Expressions, reads, calls, actions and steps in a checked program.

#[allow(unused_imports)]
use primer_plan::{EnvField, RouterOp, TextStyle};
#[allow(unused_imports)]
use std::sync::Arc;

#[allow(unused_imports)]
use crate::syntax::{Duration, Mode, Name, Operator, Side, Span, Text, TimeOfDay};
#[allow(unused_imports)]
use crate::words;
#[allow(unused_imports)]
use super::*;

impl Expr {
    /// Whether this `string` shows words, by what is written: words
    /// written out that are only spaces show none, a template shows words
    /// when a part of it has some or it holds a value, and an `if` or a
    /// `match` shows words when one of its sides may. Each kind of value
    /// has its own answer here, so a new kind is a new decision.
    ///
    /// Only a `string` is asked: content and `label` take nothing else,
    /// and a value of another type there is refused where it is written.
    /// So a refused value, and a kind no `string` is written as, may show
    /// words: it is refused already, and one mistake is refused once.
    pub fn words(&self) -> Words {
        let blank_or = |text: &str| if text.trim().is_empty() { Words::Blank } else { Words::May };
        match &self.kind {
            ExprKind::Text(text) => blank_or(text),
            ExprKind::Template(parts) => parts
                .iter()
                .map(|part| match part {
                    Part::Text(text) => blank_or(text),
                    Part::Value(_) => Words::May,
                })
                .fold(Words::Blank, Words::max),
            // Read as the view runs: it may be any words. A case name is
            // what its `match` matched, read as the view runs too.
            ExprKind::Read(read) => match read {
                Read::Prop(_)
                | Read::State(_)
                | Read::Derive(_)
                | Read::Parameter(_)
                | Read::Fact(_)
                | Read::Resource(_)
                | Read::Value { .. }
                | Read::AppOpen
                | Read::Mutation(_)
                | Read::Asked(_)
                | Read::Let(_)
                | Read::Matched(_) => Words::May,
            },
            // Worked out as the view runs: it may be any words.
            ExprKind::Field { .. }
            | ExprKind::Index { .. }
            | ExprKind::Unwrap(_)
            | ExprKind::As(_)
            | ExprKind::Call(_)
            | ExprKind::Binary { .. } => Words::May,
            ExprKind::If { then, otherwise, .. } => then.words().max(otherwise.words()),
            ExprKind::Match { cases, .. } => cases.iter().map(|case| case.value.words()).fold(Words::Blank, Words::max),
            // Refused, or never a `string`: refused where it is written.
            ExprKind::Refused
            | ExprKind::Number(_)
            | ExprKind::Negative(_)
            | ExprKind::Boolean(_)
            | ExprKind::Not(_)
            | ExprKind::IsVariant { .. }
            | ExprKind::Given { .. }
            | ExprKind::None
            | ExprKind::Duration(_)
            | ExprKind::List(_) => Words::May,
        }
    }
}

/// A state, a derive or a resource that asks a source of a component, by
/// its position among the component's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    State(usize),
    Derive(usize),
    Read(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionDecl {
    pub span: Span,
    pub name: Name,
    /// The values it takes, in order.
    pub receives: Vec<FieldDecl>,
    pub steps: Vec<Step>,
    /// Every state it writes, its own lines and the actions it runs on a
    /// line, by position, ascending.
    pub writes: Vec<usize>,
    pub home: Home,
    /// Canonical sorted capability names (`ui`, `device`, `cloud`, `host_ui`,
    /// `draft`, and static domain capability IDs) required by this action.
    pub needs: Vec<String>,
}

/// One line of an action, with what is indented under it.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// `failed = false`: a state of the component, by position.
    Assign { span: Span, state: usize, value: Expr },
    If { span: Span, condition: Expr, then: Vec<Step>, otherwise: Option<Vec<Step>> },
    /// `match plan` and its cases, in the order written: the lines of the
    /// first case whose pattern holds of `subject` run. The checker has
    /// seen that every value has a case.
    Match { span: Span, subject: Expr, cases: Vec<StepCase> },
    /// `exit`.
    Request { span: Span, request: Request },
    /// `send bought = purchase(product)`: a send with an answer type, by
    /// position, its answer landing in a mutation of the root, by
    /// position.
    SendInto { span: Span, mutation: usize, ext: ExternId, arguments: Vec<Argument> },
    /// `bought = none`: a mutation of the root, by position, cleared.
    Clear { span: Span, mutation: usize },
    /// A send with no answer type, written as a plain call:
    /// `exposed("headline")`.
    Send { span: Span, send: SendId, arguments: Vec<Argument> },
    /// `let name = value`: a value of the action's own, by its position
    /// among the action's `let`s ([`Read::Let`]), held as `ty`: the type
    /// written after its name, or the value's own.
    Let { span: Span, local: usize, value: Expr, ty: Ty },
    /// Runs another of the component's own actions, with its values: its
    /// writes land with this action's.
    Action { span: Span, action: usize, arguments: Vec<Expr> },
    /// Calls an action prop of the component, by position.
    Prop { span: Span, prop: usize, arguments: Vec<Expr> },
    /// `refresh taken`: a resource of the root that asks a source, by
    /// position, asked again.
    Refresh { span: Span, read: usize },
    /// `fire celebrate`: fires a declared trigger on this component's `animator`.
    Fire { span: Span, trigger: String },
    /// `haptic "selection"` or `haptic "medium" intensity=0.85`.
    Haptic { span: Span, preset: Expr, intensity: Option<Expr> },
}

/// One case of a `match` of lines: its pattern, and the lines it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct StepCase {
    pub span: Span,
    pub pattern: Pattern,
    /// For `Pattern::TaggedVariant`: `(local, ty)` for each non-discard binder
    /// bound by this arm, in canonical arm order matching `alt.field_indices`.
    /// In component actions, `local` is `Read::Let(local)`; in server steps, `Read::Parameter(local)`.
    pub bindings: Vec<(usize, Ty)>,
    pub steps: Vec<Step>,
}

/// A request to the flow. Written anywhere but a line of an action
/// (what a mutation's `then` runs, a request a stack's row hands a prop),
/// it runs later, as the body of an action of its
/// own, and captures nothing: it reads only the component's own members
/// and what its file has in reach, never what the action it is written in
/// receives, nor a value known there not to be `none`. Such a body writes
/// no state, and its one step is the request, `exit`. Only the root makes
/// one.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Exit,
}

/// One argument of a call, and the parameter it fills.
#[derive(Debug, Clone, PartialEq)]
pub struct Argument {
    pub span: Span,
    pub to: To,
    pub value: Expr,
}

/// What an argument fills.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// A declared parameter, by position.
    Parameter(usize),
}

/// An expression and its type.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub span: Span,
    pub ty: Ty,
    pub kind: ExprKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Number(f64),
    Boolean(bool),
    Text(String),
    /// `none`; its type is the optional its place needs.
    None,
    Duration(Duration),
    /// A template's text and values, each value made text.
    Template(Vec<Part>),
    List(Vec<Expr>),
    Read(Read),
    /// `a.b`.
    Field { of: Box<Expr>, field: Field },
    /// `prices["annual"]` or `prices[plan]`: a map keyed by an enum, read
    /// by a value of it. `plans[0]`: a list, read by a number, giving an
    /// optional.
    Index { of: Box<Expr>, index: Box<Expr> },
    /// A value that may be `none`, read where it is known not to be: inside
    /// `if x != none`, or a `match` case other than `none`. Its type is
    /// what the inner expression's optional holds.
    Unwrap(Box<Expr>),
    Call(Call),
    Not(Box<Expr>),
    Negative(Box<Expr>),
    /// `panel is creating` / `panel is Panel.creating`: tag check returning `boolean`.
    IsVariant { value: Box<Expr>, of: TaggedEnumId, variant: usize },
    Binary { operator: Operator, left: Box<Expr>, right: Box<Expr> },
    If { condition: Box<Expr>, then: Box<Expr>, otherwise: Box<Expr> },
    /// The cases in the order written; the first that holds is taken.
    Match { value: Box<Expr>, cases: Vec<Case> },
    /// `x == none` (`equal`) or `x != none`, where `x` is an optional the
    /// machine does not compare: one that holds a router, an entry, an
    /// entry's `params` or a shape that holds one. The checker decides it
    /// where the comparison is written, with the other side `none` as
    /// written or worked out (`true ? none : none`); that side
    /// is not kept, and the emitter writes the one presence test for `x`.
    Given { value: Box<Expr>, equal: bool },
    /// A value turned to the type of the place it is handed to, which is
    /// this node's: an enum's value where text is wanted, as its member's
    /// text, and a value of an enum where an enum that holds each of its
    /// members is wanted, as the same member of that one. The checker
    /// writes one wherever such a value is handed to a place, so the
    /// place reads a value of its own type.
    As(Box<Expr>),
    /// What the checker stands in for a value it refused, typed
    /// [`Ty::Refused`]. Never in a [`Checked`].
    Refused,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Value(Expr),
}

/// What a name read denotes.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// A prop of the component, by position.
    Prop(usize),
    /// A state of the component, by position.
    State(usize),
    /// A derive of the component, by position.
    Derive(usize),
    /// A value the action or function receives, by position.
    Parameter(usize),
    Fact(FactId),
    Resource(ResourceId),
    /// A value of an enum, by its position in the enum's set
    /// ([`Checked::members`]).
    Value { of: EnumId, value: usize },
    /// The core fact `app.open` (`nux/app`).
    AppOpen,
    /// A mutation of the root, by position: the answer it holds, or
    /// `none`.
    Mutation(usize),
    /// A resource of the root that asks a source, by position: its latest
    /// answer, or the empty value of its type before one.
    Asked(usize),
    /// A value an action names with `let`, by its position among the
    /// action's `let`s.
    Let(usize),
    /// The name a `case some(v)` of a value or a view gives, by the id of
    /// the case that declares it ([`Case::declares`]): what that `match`
    /// matched, with its `?` taken off. It is worked out once, in a value
    /// where the `match` is and in a view at the start of each body that
    /// reads it, never again where the name is read.
    Matched(usize),
}

/// Which field a field read reads.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    /// A field of a shape, by position.
    Shape { shape: ShapeId, index: usize },
    /// What an entry of the stack holds: `e.id`, `e.name`, `e.params`,
    /// `e.presented`, and a parameter read from `e.params`.
    Entry(EntryField),
}

/// What is read of an entry of the stack.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryField {
    Id,
    Name,
    Params,
    Presented,
    /// A parameter, read from `e.params`: for each route the entry may be,
    /// the route and the parameter's position in its path.
    Param { name: String, at: Vec<(usize, u16)> },
}

/// One of the router's functions.
#[derive(Debug, Clone, PartialEq)]
pub enum RouterCall {
    /// The router's starting value: no entries.
    New,
    /// `path("detail", id)`: a route of the table, by position, and its
    /// parameters' values in path order.
    Path { route: usize, values: Vec<Expr> },
    /// `push(nav, place)`, `replace`, `go`, `back(nav)`, `empty(nav)`: the
    /// router it is handed changed, with the place it is handed, a
    /// [`RouterCall::Path`].
    Change { change: Change, router: Box<Expr>, place: Option<Box<Expr>> },
    /// `top(nav)`: the entry on top of the router it is handed, or `none`.
    Top { router: Box<Expr> },
    /// `depth(nav)`: how many entries the router it is handed holds.
    Depth { router: Box<Expr> },
    /// `query(e, "code")`: the first value of the name, decoded, in the
    /// query of the address the entry it is handed came from; `""` when
    /// there is none.
    Query { entry: Box<Expr>, name: String },
}

impl Expr {
    /// Each expression this one is made of, straight beneath it, in the
    /// order written.
    pub fn each_part<'e>(&'e self, visit: &mut impl FnMut(&'e Expr)) {
        match &self.kind {
            ExprKind::Number(_) | ExprKind::Boolean(_) | ExprKind::Text(_) | ExprKind::None | ExprKind::Duration(_) | ExprKind::Read(_) | ExprKind::Refused => {}
            ExprKind::Template(parts) => {
                for part in parts { // unmetered: the template's own parts, each typed and charged once
                    if let Part::Value(value) = part {
                        visit(value);
                    }
                }
            }
            ExprKind::List(items) => items.iter().for_each(visit), // unmetered: the list's own items, each typed and charged once
            ExprKind::Field { of, .. }
            | ExprKind::Unwrap(of)
            | ExprKind::Not(of)
            | ExprKind::Negative(of)
            | ExprKind::IsVariant { value: of, .. }
            | ExprKind::Given { value: of, .. }
            | ExprKind::As(of) => visit(of),
            ExprKind::Index { of, index } => {
                visit(of);
                visit(index);
            }
            ExprKind::Binary { left, right, .. } => {
                visit(left);
                visit(right);
            }
            ExprKind::If { condition, then, otherwise } => {
                visit(condition);
                visit(then);
                visit(otherwise);
            }
            ExprKind::Match { value, cases } => {
                visit(value);
                cases.iter().for_each(|case| visit(&case.value)); // unmetered: the match's own cases, each typed and charged once
            }
            ExprKind::Call(call) => match call {
                Call::Function { arguments, .. } => arguments.iter().for_each(|argument| visit(&argument.value)), // unmetered: the call's own arguments, each typed and charged once
                Call::Shape { spread, fields, .. } => {
                    if let Some(base) = spread {
                        visit(base);
                    }
                    for field in fields { // unmetered: the shape's own fields, each typed and charged once
                        if let ShapeField::Explicit(expr) = field {
                            visit(expr);
                        }
                    }
                }
                Call::TaggedVariant { arguments, .. } => arguments.iter().for_each(visit), // unmetered: the variant's own arguments, each typed and charged once
                Call::Since(of)
                | Call::Valid { of, .. }
                | Call::Problem { of, .. }
                | Call::BuiltinLength(of)
                | Call::BuiltinAbs(of)
                | Call::BuiltinParseInt(of)
                | Call::BuiltinParseNumber(of)
                | Call::BuiltinRound { value: of, .. }
                | Call::BuiltinSum { list: of, .. }
                | Call::BuiltinSortBy { list: of, .. } => visit(of),
                Call::BuiltinParseDigits { text, width } => {
                    visit(text);
                    visit(width);
                }
                Call::BuiltinMap { list, body, .. }
                | Call::BuiltinFilter { list, body, .. }
                | Call::BuiltinFind { list, body, .. }
                | Call::BuiltinAny { list, body, .. }
                | Call::BuiltinAll { list, body, .. }
                | Call::BuiltinCount { list, body, .. } => {
                    visit(list);
                    visit(body);
                }
                Call::BuiltinContains { list, value }
                | Call::BuiltinRemove { list, value }
                | Call::BuiltinAppend { list, value }
                | Call::BuiltinToggle { list, value } => {
                    visit(list);
                    visit(value);
                }
                Call::Router(RouterCall::Path { values, .. }) => values.iter().for_each(visit), // unmetered: the path's own values, each typed and charged once
                Call::Router(RouterCall::Change { router, place, .. }) => {
                    visit(router);
                    if let Some(place) = place {
                        visit(place);
                    }
                }
                Call::Router(RouterCall::Top { router } | RouterCall::Depth { router }) => visit(router),
                Call::Router(RouterCall::Query { entry, name: _ }) => visit(entry),
                Call::Router(RouterCall::New)
                | Call::Pending(_)
                | Call::Failed(_)
                | Call::Failure(_)
                | Call::ReadPending(_)
                | Call::ReadFailed(_)
                | Call::ReadFailure(_)
                | Call::Current(_)
                | Call::Env(_)
                | Call::HasSlot(_) => {}
            },
        }
    }
}

/// How a router is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Push,
    Replace,
    Go,
    Back,
    Empty,
    /// `open(nav, path(…))`: the stack replaced by the route over the
    /// routes its row is nested under.
    Open,
}

impl Change {
    /// The plan's op it is written as: the one mapping from a change to
    /// the plan's, so whether it can show a component that was not showing
    /// ([`RouterOp::grows`]) and how many values it takes are the plan's.
    pub fn op(self) -> RouterOp {
        match self {
            Change::Push => RouterOp::Push,
            Change::Replace => RouterOp::Replace,
            Change::Go => RouterOp::Go,
            Change::Back => RouterOp::Back,
            Change::Empty => RouterOp::Empty,
            Change::Open => RouterOp::Open,
        }
    }
}

/// Where one field of a constructed [`Call::Shape`] value comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeField {
    /// Provided explicitly by a field argument, shape default, or implicit `none`.
    Explicit(Expr),
    /// Copied from the leading `..base` spread expression on `src_shape` at `src_index`.
    Copied {
        src_shape: ShapeId,
        src_index: usize,
        field_name: String,
    },
}

impl ShapeField {
    /// The explicit expression for this field, or `None` when copied from a spread base.
    pub fn explicit(&self) -> Option<&Expr> {
        match self {
            Self::Explicit(expr) => Some(expr),
            Self::Copied { .. } => None,
        }
    }
}

/// A call that gives a value.
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    /// A declared function, its body worked out where it is called.
    Function { function: FunctionId, arguments: Vec<Argument> },
    /// A shape written out, its fields in the shape's order, with optional
    /// leading `..base` spread base (evaluated once).
    Shape { shape: ShapeId, spread: Option<Box<Expr>>, fields: Vec<ShapeField> },
    /// A tagged-enum variant constructor: `Panel.creating("Notes")` or `closed`.
    TaggedVariant { of: TaggedEnumId, variant: usize, arguments: Vec<Expr> },
    /// `pending(bought)`: whether a send into the mutation, by position,
    /// is out or waits its turn.
    Pending(usize),
    /// `failed(bought)`: whether the latest send into the mutation failed
    /// with no answer.
    Failed(usize),
    /// `failure(bought)`: why, an `option<Failure>`.
    Failure(usize),
    /// `pending(taken)`: whether an ask of the resource of the root, by
    /// position, is out.
    ReadPending(usize),
    /// `failed(taken)`: whether the resource's latest ask failed with no
    /// answer.
    ReadFailed(usize),
    /// `failure(taken)`: why, an `option<Failure>`.
    ReadFailure(usize),
    /// `current(taken)`: whether the resource shows an answer to the
    /// arguments it asks with now.
    Current(usize),
    /// `since(x)`: how long ago `x` was. Of a `moment` or an
    /// `option<moment>`, the time from it to the event, a `duration` or an
    /// `option<duration>`; of a boolean fact (a read of `here`, of a
    /// `resource server` boolean, or of a boolean `derive` outside any
    /// component), how long ago it last became true, an
    /// `option<duration>`, `none` while it never has.
    Since(Box<Expr>),
    /// `valid(intake)`: whether a value of the shape, one with a rule on a
    /// field it reads inward, passes every rule.
    Valid { shape: ShapeId, of: Box<Expr> },
    /// `problem(intake.email)`: the word of the first rule the field's
    /// value breaks, or `none`. `of` is the read of the field, the field
    /// at `field` of `shape`, which carries a rule.
    Problem { shape: ShapeId, field: usize, of: Box<Expr> },
    /// One of the router's functions.
    Router(RouterCall),
    /// `env(width)`, `env(height)`, `env(locale)`, `env(platform)`.
    Env(EnvField),
    /// `has_slot()` / `has_slot(<name>)`: compile-time boolean folded during
    /// call-site slot specialization (`emit/slots.rs`).
    HasSlot(Option<String>),
    /// `length(xs)` (`profile = "app"`): list length via `Builtin::Length`.
    BuiltinLength(Box<Expr>),
    /// `abs(x)` (`profile = "app"`): numeric absolute value via `Builtin::Abs`.
    BuiltinAbs(Box<Expr>),
    /// `parse_digits(text, width)` -> `option<number>` via `Builtin::ParseDigits`.
    BuiltinParseDigits { text: Box<Expr>, width: Box<Expr> },
    /// `parse_int(text)` -> `option<number>` via `Builtin::ParseInt`.
    BuiltinParseInt(Box<Expr>),
    /// `parse_number(text)` -> `option<number>` via `Builtin::ParseNumber`.
    BuiltinParseNumber(Box<Expr>),
    /// `map(xs, x => body)` (`profile = "app"`): list map via `Instr::Map`.
    BuiltinMap { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `filter(xs, x => pred)` (`profile = "app"`): list filter via `Instr::Filter`.
    BuiltinFilter { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `find(xs, x => pred)` -> `option<T>` (compile-only over `Filter` + `Item(0)`).
    BuiltinFind { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `any(xs, x => pred)` -> `boolean` (compile-only over `Filter` + `Length > 0`).
    BuiltinAny { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `all(xs, x => pred)` -> `boolean` (compile-only over `Filter(not pred)` + `Length == 0`).
    BuiltinAll { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `count(xs, x => pred)` -> `number` (compile-only over `Filter` + `Length`).
    BuiltinCount { list: Box<Expr>, item_id: usize, body: Box<Expr> },
    /// `contains(xs, val)` -> `boolean` (compile-only over single-eval `SetLocal` + `Filter` + `Length > 0`).
    BuiltinContains { list: Box<Expr>, value: Box<Expr> },
    /// `remove(xs, val)` -> `T[]` (compile-only over single-eval `SetLocal` + `Filter`).
    BuiltinRemove { list: Box<Expr>, value: Box<Expr> },
    /// `append(xs, val)` -> `T[]` (lowered to `Builtin::Append`).
    BuiltinAppend { list: Box<Expr>, value: Box<Expr> },
    /// `toggle(xs, val)` -> `T[]` (single-eval `SetLocal` + `contains ? remove : append`).
    BuiltinToggle { list: Box<Expr>, value: Box<Expr> },
    /// `round(x[, digits])` (operation-only pure builtin).
    BuiltinRound { value: Box<Expr>, digits: Option<u8> },
    /// `sum(xs[, x => x.field])` (operation-only pure builtin).
    BuiltinSum { list: Box<Expr>, field: Option<String> },
    /// `sort_by(xs, x => x.field[, dir])` (operation-only pure builtin).
    BuiltinSortBy { list: Box<Expr>, field: String, desc: bool },
}

/// `case none => "Ten quiet minutes"`.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub span: Span,
    pub pattern: Pattern,
    pub value: Expr,
    /// For a `case some(v)` of a value or a view: the id its name reads
    /// what the `match` matched by ([`Read::Matched`]), in this case's
    /// value or, in a view, in what this case shows.
    pub declares: Option<usize>,
    /// For `Pattern::TaggedVariant` in an expression `match`: `(matched_id, ty)`
    /// for each non-discard binder bound by this arm, in canonical arm order
    /// matching `alt.field_indices`.
    pub bindings: Vec<(usize, Ty)>,
}

/// One alternative inside a [`Pattern::TaggedVariant`].
#[derive(Debug, Clone, PartialEq)]
pub struct TaggedVariantAlt {
    pub variant: usize,
    /// Payload field index `0..variant.fields.len()` for each non-discard
    /// binder of the arm, in canonical arm binder order.
    pub field_indices: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    /// `case none`.
    None,
    /// `none`, of a value the machine does not compare, as
    /// [`ExprKind::Given`] says: the checker decides it, and the emitter
    /// asks it with the one presence test.
    NotGiven,
    /// `case some(v)` on an `option<T>`, or trailing `case _` on an open
    /// `string` / `number` subject.
    Else,
    /// `case "a"` or `case "a", "b"` on a closed `enum<…>`: the enum id and
    /// each matched member's position in its set ([`Checked::sets`]).
    Enum { of: EnumId, values: Vec<usize> },
    /// `case closed`, `case creating(draft)`, or `case searching(q), creating(q)`
    /// on a declared [`Ty::TaggedEnum`].
    TaggedVariant { of: TaggedEnumId, alts: Vec<TaggedVariantAlt> },
    /// `case "a"` or `case "a", "b"` on an open `string` subject.
    Text(Vec<String>),
    /// `case 1` or `case 1, 2` on an open `number` subject (with `-0.0`
    /// canonicalized to `0.0`).
    Number(Vec<f64>),
}

/// Whether lines of steps hold a `let` that waits for an answer, at any
/// depth: where the steps are cut into the actions that run after it.
pub fn cuts(steps: &[Step]) -> bool {
    steps.iter().any(|step| match step { // unmetered: each line once, charged as it was checked
        Step::SendInto { .. } => true,
        Step::If { then, otherwise, .. } => cuts(then) || otherwise.as_deref().is_some_and(cuts),
        Step::Match { cases, .. } => cases.iter().any(|case| cuts(&case.steps)), // unmetered: as above
        _ => false,
    })
}

/// Whether lines of steps hold a `let` that still waits at run time (not
/// already resolved to a publish-time media asset).
pub fn cuts_runtime(steps: &[Step], awaited: &[Awaited]) -> bool {
    steps.iter().any(|step| match step { // unmetered: each line once, charged as it was checked
        Step::SendInto { mutation, .. } => awaited.get(*mutation).is_none_or(|waits| waits.media_asset.is_none()),
        Step::If { then, otherwise, .. } => {
            cuts_runtime(then, awaited) || otherwise.as_deref().is_some_and(|other| cuts_runtime(other, awaited))
        }
        Step::Match { cases, .. } => cases.iter().any(|case| cuts_runtime(&case.steps, awaited)), // unmetered: as above
        _ => false,
    })
}

/// Compile-time constant value produced while evaluating expressions
/// containing `Call::HasSlot`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SlotConst {
    Bool(bool),
    Number(f64),
    Text(String),
    None,
    Enum(EnumId, usize),
}

/// Which arms of a `ViewNode::Match` remain reachable after folding `has_slot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SlotArms {
    /// No arm was pruned by `has_slot` (all arms remain reachable).
    All,
    /// At least one arm/branch was pruned by `has_slot`; only the indices in
    /// `arms` remain reachable, and `can_miss` is true if the selector can
    /// still evaluate out-of-range (e.g. a no-`else` `else if` chain).
    Subset {
        arms: std::collections::BTreeSet<usize>,
        can_miss: bool,
    },
}

impl SlotArms {
    pub(crate) fn contains(&self, arm: usize) -> bool {
        match self {
            SlotArms::All => true,
            SlotArms::Subset { arms, .. } => arms.contains(&arm),
        }
    }

    pub(crate) fn pruned(&self) -> bool {
        matches!(self, SlotArms::Subset { .. })
    }

    pub(crate) fn is_empty(&self) -> bool {
        matches!(self, SlotArms::Subset { arms, .. } if arms.is_empty())
    }

    /// Returns `Some(arm)` only when `arm` is guaranteed to render
    /// unconditionally (a single reachable arm with no miss path).
    pub(crate) fn unconditional_single(&self) -> Option<usize> {
        match self {
            SlotArms::Subset { arms, can_miss: false } if arms.len() == 1 => arms.first().copied(),
            _ => None,
        }
    }
}

/// Extracts a [`SlotConst`] from an already-constant literal expression.
pub(crate) fn slot_const_of_literal(expr: &Expr) -> Option<SlotConst> {
    match &expr.kind {
        ExprKind::Boolean(b) => Some(SlotConst::Bool(*b)),
        ExprKind::Number(n) => Some(SlotConst::Number(*n)),
        ExprKind::Text(s) => Some(SlotConst::Text(s.clone())),
        ExprKind::None => Some(SlotConst::None),
        ExprKind::Read(Read::Value { of, value }) => Some(SlotConst::Enum(*of, *value)),
        _ => None,
    }
}

/// Shared compile-time equality semantics for [`SlotConst`] values used by
/// both checking/diffing (`eval_slot_const`) and lowering (`HasSlotFolder`).
pub(crate) fn slot_consts_eq(a: &SlotConst, b: &SlotConst) -> Option<bool> {
    match (a, b) {
        (SlotConst::Bool(x), SlotConst::Bool(y)) => Some(x == y),
        (SlotConst::Text(x), SlotConst::Text(y)) => Some(x == y),
        (SlotConst::Number(x), SlotConst::Number(y)) => Some(x == y),
        (SlotConst::Enum(ox, vx), SlotConst::Enum(oy, vy)) if ox == oy => Some(vx == vy),
        (SlotConst::None, SlotConst::None) => Some(true),
        _ => None,
    }
}

/// Finds the first matching non-binding case index for a constant `val`.
pub(crate) fn match_slot_case(
    cases: &[Case],
    val: &SlotConst,
    meter: Option<&crate::check::meter::Meter>,
) -> Option<usize> {
    let idx = match val {
        SlotConst::None => {
            for (i, c) in cases.iter().enumerate() { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return None;
                }
                if matches!(c.pattern, Pattern::None | Pattern::NotGiven) {
                    return (c.declares.is_none() && c.bindings.is_empty()).then_some(i);
                }
            }
            return None;
        }
        SlotConst::Text(s) => {
            for (i, c) in cases.iter().enumerate() { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return None;
                }
                let hit = match &c.pattern {
                    Pattern::Text(vs) => vs.iter().any(|v| { // unmetered: metered inside loop
                        if let Some(m) = meter { m.charge(1); }
                        v == s
                    }),
                    Pattern::Else => true,
                    _ => false,
                };
                if hit {
                    return (c.declares.is_none() && c.bindings.is_empty()).then_some(i);
                }
            }
            return None;
        }
        SlotConst::Number(n) => {
            let cn = if *n == 0.0 { 0.0 } else { *n };
            for (i, c) in cases.iter().enumerate() { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return None;
                }
                let hit = match &c.pattern {
                    Pattern::Number(vs) => vs.iter().any(|&v| { // unmetered: metered inside loop
                        if let Some(m) = meter { m.charge(1); }
                        v == cn
                    }),
                    Pattern::Else => true,
                    _ => false,
                };
                if hit {
                    return (c.declares.is_none() && c.bindings.is_empty()).then_some(i);
                }
            }
            return None;
        }
        SlotConst::Enum(of, v) => {
            for (i, c) in cases.iter().enumerate() { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return None;
                }
                let hit = match &c.pattern {
                    Pattern::Enum { of: pat_of, values } => pat_of == of && values.iter().any(|m| { // unmetered: metered inside loop
                        if let Some(meter) = meter { meter.charge(1); }
                        m == v
                    }),
                    Pattern::Else => true,
                    _ => false,
                };
                if hit {
                    return (c.declares.is_none() && c.bindings.is_empty()).then_some(i);
                }
            }
            return None;
        }
        SlotConst::Bool(_) => return None,
    };
    #[allow(unreachable_code)]
    idx
}

/// Evaluates `expr` against `lookup(slot) -> Option<bool>`, returning
/// `Some((value, used_has_slot))`. `used_has_slot` is `true` only when a
/// `Call::HasSlot` actually participated in reducing `expr`, ensuring that
/// literal `if false` (with no `has_slot`) is treated identically across
/// emission, validation, test resolution, and semantic diff.
pub(crate) fn eval_slot_const(
    expr: &Expr,
    lookup: &dyn Fn(&Option<String>) -> Option<bool>,
    meter: Option<&crate::check::meter::Meter>,
    depth: usize,
) -> Option<(SlotConst, bool)> {
    if depth > 16 {
        return None;
    }
    if let Some(m) = meter && !m.charge(1) {
        return None;
    }
    let next = depth.saturating_add(1);
    match &expr.kind {
        ExprKind::Boolean(b) => Some((SlotConst::Bool(*b), false)),
        ExprKind::Number(n) => Some((SlotConst::Number(*n), false)),
        ExprKind::Text(s) => {
            if let Some(m) = meter && !m.charge(s.len()) {
                return None;
            }
            Some((SlotConst::Text(s.clone()), false))
        }
        ExprKind::None => Some((SlotConst::None, false)),
        ExprKind::Read(Read::Value { of, value }) => Some((SlotConst::Enum(*of, *value), false)),
        ExprKind::Call(Call::HasSlot(slot)) => lookup(slot).map(|b| (SlotConst::Bool(b), true)),
        ExprKind::Not(inner) => match eval_slot_const(inner, lookup, meter, next)? {
            (SlotConst::Bool(b), h) => Some((SlotConst::Bool(!b), h)),
            _ => None,
        },
        ExprKind::Binary { operator: Operator::And, left, right } => {
            let l = eval_slot_const(left, lookup, meter, next);
            let r = eval_slot_const(right, lookup, meter, next);
            match (l, r) {
                (Some((SlotConst::Bool(false), lh)), r) => {
                    Some((SlotConst::Bool(false), lh || r.is_some_and(|(_, rh)| rh)))
                }
                (l, Some((SlotConst::Bool(false), rh))) => {
                    Some((SlotConst::Bool(false), rh || l.is_some_and(|(_, lh)| lh)))
                }
                (Some((SlotConst::Bool(true), lh)), Some((SlotConst::Bool(true), rh))) => {
                    Some((SlotConst::Bool(true), lh || rh))
                }
                _ => None,
            }
        }
        ExprKind::Binary { operator: Operator::Or, left, right } => {
            let l = eval_slot_const(left, lookup, meter, next);
            let r = eval_slot_const(right, lookup, meter, next);
            match (l, r) {
                (Some((SlotConst::Bool(true), lh)), r) => {
                    Some((SlotConst::Bool(true), lh || r.is_some_and(|(_, rh)| rh)))
                }
                (l, Some((SlotConst::Bool(true), rh))) => {
                    Some((SlotConst::Bool(true), rh || l.is_some_and(|(_, lh)| lh)))
                }
                (Some((SlotConst::Bool(false), lh)), Some((SlotConst::Bool(false), rh))) => {
                    Some((SlotConst::Bool(false), lh || rh))
                }
                _ => None,
            }
        }
        ExprKind::Binary { operator: op @ (Operator::Equal | Operator::NotEqual), left, right } => {
            let (lv, lh) = eval_slot_const(left, lookup, meter, next)?;
            let (rv, rh) = eval_slot_const(right, lookup, meter, next)?;
            let eq = slot_consts_eq(&lv, &rv)?;
            Some((SlotConst::Bool(if *op == Operator::Equal { eq } else { !eq }), lh || rh))
        }
        ExprKind::If { condition, then, otherwise } => {
            let (SlotConst::Bool(b), ch) = eval_slot_const(condition, lookup, meter, next)? else {
                return None;
            };
            let branch = if b { then } else { otherwise };
            let (val, bh) = eval_slot_const(branch, lookup, meter, next)?;
            Some((val, ch || bh))
        }
        ExprKind::Template(parts) => {
            let mut joined = String::new();
            let mut any_h = false;
            for part in parts { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return None;
                }
                match part {
                    Part::Text(s) => {
                        if let Some(m) = meter && !m.charge(s.len()) {
                            return None;
                        }
                        joined.push_str(s);
                    }
                    Part::Value(v) => {
                        let (SlotConst::Text(s), vh) = eval_slot_const(v, lookup, meter, next)? else {
                            return None;
                        };
                        if let Some(m) = meter && !m.charge(s.len()) {
                            return None;
                        }
                        any_h |= vh;
                        joined.push_str(&s);
                    }
                }
            }
            Some((SlotConst::Text(joined), any_h))
        }
        ExprKind::Match { value, cases } => {
            let (val, vh) = eval_slot_const(value, lookup, meter, next)?;
            let idx = match_slot_case(cases, &val, meter)?;
            let case = cases.get(idx)?;
            let (res, ch) = eval_slot_const(&case.value, lookup, meter, next)?;
            Some((res, vh || ch))
        }
        _ => None,
    }
}

/// Evaluates `expr` as a compile-time `has_slot`-dependent boolean. Returns
/// `None` when `expr` is dynamic or does not depend on `has_slot`.
pub(crate) fn eval_slot_bool(
    expr: &Expr,
    lookup: &dyn Fn(&Option<String>) -> Option<bool>,
    meter: Option<&crate::check::meter::Meter>,
    depth: usize,
) -> Option<bool> {
    match eval_slot_const(expr, lookup, meter, depth) {
        Some((SlotConst::Bool(b), true)) => Some(b),
        _ => None,
    }
}

/// Determines which arms in `0..num_cases` of a `ViewNode::Match` remain
/// reachable after folding `has_slot` in `arm` (handling `if`/`else if` chains
/// with mixed slot + runtime conditions AND value `match` expressions).
pub(crate) fn reachable_slot_arms(
    arm: &Expr,
    num_cases: usize,
    lookup: &dyn Fn(&Option<String>) -> Option<bool>,
    meter: Option<&crate::check::meter::Meter>,
    depth: usize,
) -> SlotArms {
    #[allow(clippy::too_many_arguments)]
    fn collect(
        expr: &Expr,
        num_cases: usize,
        lookup: &dyn Fn(&Option<String>) -> Option<bool>,
        meter: Option<&crate::check::meter::Meter>,
        depth: usize,
        out: &mut std::collections::BTreeSet<usize>,
        can_miss: &mut bool,
        pruned: &mut bool,
    ) -> bool {
        if depth > 16 {
            return false;
        }
        if let Some(m) = meter && !m.charge(1) {
            return false;
        }
        let next = depth.saturating_add(1);
        match &expr.kind {
            ExprKind::Number(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 => {
                let idx = *n as usize;
                if idx < num_cases {
                    out.insert(idx);
                } else {
                    *can_miss = true;
                }
                true
            }
            ExprKind::If { condition, then, otherwise } => {
                if let Some(b) = eval_slot_bool(condition, lookup, meter, next) {
                    *pruned = true;
                    collect(if b { then } else { otherwise }, num_cases, lookup, meter, next, out, can_miss, pruned)
                } else {
                    collect(then, num_cases, lookup, meter, next, out, can_miss, pruned)
                        && collect(otherwise, num_cases, lookup, meter, next, out, can_miss, pruned)
                }
            }
            ExprKind::Match { value, cases } => {
                if let Some((val, true)) = eval_slot_const(value, lookup, meter, next)
                    && let Some(idx) = match_slot_case(cases, &val, meter)
                    && let Some(case) = cases.get(idx)
                {
                    *pruned = true;
                    return collect(&case.value, num_cases, lookup, meter, next, out, can_miss, pruned);
                }
                for case in cases { // unmetered: metered inside recursive collect
                    if !collect(&case.value, num_cases, lookup, meter, next, out, can_miss, pruned) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    let mut out = std::collections::BTreeSet::new();
    let mut can_miss = false;
    let mut pruned = false;
    if collect(arm, num_cases, lookup, meter, depth, &mut out, &mut can_miss, &mut pruned) && pruned {
        SlotArms::Subset { arms: out, can_miss }
    } else {
        SlotArms::All
    }
}

/// Collects the set of case indices (`< num_cases`) that appear in an
/// already-folded `ViewNode::Match::arm` selector expression, returning `None`
/// if the selector shape is opaque.
pub(crate) fn reachable_folded_arms(
    arm: &Expr,
    num_cases: usize,
    meter: &crate::check::meter::Meter,
    depth: usize,
) -> Option<std::collections::BTreeSet<usize>> {
    fn walk(
        expr: &Expr,
        num_cases: usize,
        meter: &crate::check::meter::Meter,
        depth: usize,
        out: &mut std::collections::BTreeSet<usize>,
    ) -> bool {
        if depth > 16 || !meter.charge(1) {
            return false;
        }
        let next = depth.saturating_add(1);
        match &expr.kind {
            ExprKind::Number(n) if n.is_finite() && *n >= 0.0 && n.fract() == 0.0 => {
                let idx = *n as usize;
                if idx < num_cases {
                    out.insert(idx);
                }
                true
            }
            ExprKind::If { then, otherwise, .. } => {
                walk(then, num_cases, meter, next, out) && walk(otherwise, num_cases, meter, next, out)
            }
            ExprKind::Match { cases, .. } => {
                for case in meter.each(cases) {
                    if !walk(&case.value, num_cases, meter, next, out) {
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    let mut out = std::collections::BTreeSet::new();
    walk(arm, num_cases, meter, depth, &mut out).then_some(out)
}

/// Evaluates whether a string expression (`text` content or `label=`) may
/// speak after folding `has_slot`, returning `(words, folded_by_has_slot)`.
pub(crate) fn eval_slot_words(
    expr: &Expr,
    lookup: &dyn Fn(&Option<String>) -> Option<bool>,
    meter: Option<&crate::check::meter::Meter>,
    depth: usize,
) -> (Words, bool) {
    if depth > 16 {
        return (expr.words(), false);
    }
    if let Some(m) = meter && !m.charge(1) {
        return (expr.words(), false);
    }
    let next = depth.saturating_add(1);
    let blank_or = |text: &str| if text.trim().is_empty() { Words::Blank } else { Words::May };
    match &expr.kind {
        ExprKind::Text(text) => (blank_or(text), false),
        ExprKind::Template(parts) => {
            let mut words = Words::Blank;
            let mut folded = false;
            for part in parts { // unmetered: metered inside loop
                if let Some(m) = meter && !m.charge(1) {
                    return (Words::May, folded);
                }
                match part {
                    Part::Text(text) => words = words.max(blank_or(text)),
                    Part::Value(v) => {
                        let (w, f) = eval_slot_words(v, lookup, meter, next);
                        words = words.max(w);
                        folded |= f;
                    }
                }
            }
            (words, folded)
        }
        ExprKind::If { condition, then, otherwise } => {
            if let Some(b) = eval_slot_bool(condition, lookup, meter, next) {
                let (w, _) = eval_slot_words(if b { then } else { otherwise }, lookup, meter, next);
                (w, true)
            } else {
                let (tw, tf) = eval_slot_words(then, lookup, meter, next);
                let (ow, of) = eval_slot_words(otherwise, lookup, meter, next);
                (tw.max(ow), tf || of)
            }
        }
        ExprKind::Match { value, cases } => {
            if let Some((val, true)) = eval_slot_const(value, lookup, meter, next)
                && let Some(idx) = match_slot_case(cases, &val, meter)
                && let Some(case) = cases.get(idx)
            {
                let (w, _) = eval_slot_words(&case.value, lookup, meter, next);
                return (w, true);
            }
            let mut words = Words::Blank;
            let mut folded = false;
            for case in cases { // unmetered: metered inside recursive call
                let (w, f) = eval_slot_words(&case.value, lookup, meter, next);
                words = words.max(w);
                folded |= f;
            }
            (words, folded)
        }
        _ => (expr.words(), false),
    }
}
