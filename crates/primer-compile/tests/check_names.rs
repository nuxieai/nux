//! The one rule for names, cell by cell.
//!
//! Every kind of thing that owns a name, crossed with every place a name
//! is written. Each cell is a small program in which a name of one kind,
//! in the innermost scope it can have at that place, shadows or collides
//! with a thing of another kind that the place takes, or is spelled like
//! a word of the language. The one rule says what the program is: the
//! innermost binding the place's namespace holds is what the name means,
//! so the program is clean when the place takes that kind, and otherwise
//! refused at the place with a message that names what it is. Two things
//! of one scope with one name are `name.declared_twice`.
//!
//! The expected result comes from the tables here ([`level`], [`takes`],
//! [`refused_as`], [`hides_state`], [`phrase`], [`tag`], [`in_values`] and
//! [`in_types`]), never from the checker. The scopes, innermost first, are
//! the chain the checker's resolver walks: what an action receives, a
//! component's own names, then the file's names.
//!
//! Two namespaces, told apart by the place: where a type is written, only
//! shapes are names, and the type words mean themselves; where a
//! value or a line is, every declared name is, and the value words mean
//! themselves. No word is in a scope: a thing of a namespace spelled like
//! a word of it is `name.reserved` where it is declared, and a thing named
//! like a word of the other namespace does not meet it at all.
//!
//! The name of a send with an answer type also begins the step of a test
//! that answers it, so such a send takes no word a step begins with
//! ([`in_steps`]). Those words mean
//! nothing in a program, so anything else named one is any other name.
//!
//! Every clean cell is walked whole ([`support::placeholders`]), and what
//! its place resolved to is read back from the checked program and
//! compared with the kind the rule says it means.

mod support;

use std::io::Write as _;

use primer_compile::checked::{Checked, ComponentDecl, Ty};
use primer_compile::refusals::{Refusal, Refused};

/// What owns a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Prop,
    State,
    Derive,
    /// A value an action receives.
    Parameter,
    Action,
    Component,
    Shape,
    Function,
    Resource,
    /// A send with an answer type.
    Answered,
    /// A send with no answer type.
    Told,
    /// A mutation of the root, which holds what a send answers.
    Mutation,
    Fact,
    /// A word of the language: it means itself, and nothing of its
    /// namespace is named it.
    Word(&'static str),
}

const DECLARED: [Kind; 13] = [
    Kind::Prop,
    Kind::State,
    Kind::Derive,
    Kind::Parameter,
    Kind::Action,
    Kind::Component,
    Kind::Shape,
    Kind::Function,
    Kind::Resource,
    Kind::Answered,
    Kind::Told,
    Kind::Mutation,
    Kind::Fact,
];

/// The words that mean themselves where a value or a line is written.
const VALUE_WORDS: [&str; 1] = ["exit"];

/// The words that mean themselves where a type is written, each one a
/// prop's type may be. `map` and `enum` are written with what they hold
/// ([`arguments`]).
const TYPE_WORDS: [&str; 8] = ["number", "boolean", "string", "duration", "moment", "action", "map", "enum"];

/// The words a step of a test begins with.
const STEP_WORDS: [&str; 9] = ["given", "clock", "event", "tap", "app", "offline", "online", "on", "expect"];

const REQUESTS: [&str; 1] = ["exit"];

fn words() -> impl Iterator<Item = &'static str> {
    VALUE_WORDS.into_iter().chain(TYPE_WORDS).chain(STEP_WORDS)
}

/// Whether a kind's name lives where values and lines are written: every
/// declared name, a shape too, which is handed in and written out as a
/// value.
fn in_values(kind: Kind) -> bool {
    match kind {
        Kind::Word(word) => VALUE_WORDS.contains(&word),
        _ => true,
    }
}

/// Whether a kind's name lives where types are written.
fn in_types(kind: Kind) -> bool {
    match kind {
        Kind::Word(word) => TYPE_WORDS.contains(&word),
        kind => kind == Kind::Shape,
    }
}

/// Whether a kind's name begins a step of a test: a send's with an answer
/// type, which begins the step that answers it.
fn in_steps(kind: Kind) -> bool {
    match kind {
        Kind::Word(word) => STEP_WORDS.contains(&word),
        kind => kind == Kind::Answered,
    }
}

/// Whether a thing of `kind` named `word` is refused where it is
/// declared: it lives in the word's namespace.
fn reserved(kind: Kind, word: &'static str) -> bool {
    let both = |namespace: fn(Kind) -> bool| namespace(kind) && namespace(Kind::Word(word));
    both(in_values) || both(in_types) || both(in_steps)
}

/// A scope, innermost first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Local,
    Member,
    File,
    /// Past every scope: where a word is.
    Word,
}

fn level(kind: Kind) -> Level {
    match kind {
        Kind::Parameter => Level::Local,
        Kind::Prop | Kind::State | Kind::Derive | Kind::Action | Kind::Mutation => Level::Member,
        Kind::Component | Kind::Shape | Kind::Function | Kind::Resource | Kind::Answered | Kind::Told | Kind::Fact => Level::File,
        // A word is in no scope: it is never a cell's other but by name.
        Kind::Word(_) => Level::Word,
    }
}

/// Where a name is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    /// `derive d = x`, or `if x` in an action that receives `x`.
    Read,
    /// `derive d = x()`.
    Call,
    /// A line of an action: `x`.
    Line,
    /// `x = true`.
    Assign,
    /// `send x = ping()`.
    Into,
    /// A prop of the stack's row: `Home(close=x)`.
    Fill,
    /// `change(x)` beneath a task.
    Schedule,
    /// `pending(x)`.
    Pending,
    /// A prop's type: `s: x?`.
    Type,
    /// `when x` after a task's name.
    When,
}

const SITES: [Site; 10] = [
    Site::Read,
    Site::Call,
    Site::Line,
    Site::Assign,
    Site::Into,
    Site::Fill,
    Site::Schedule,
    Site::Pending,
    Site::Type,
    Site::When,
];

fn is_request(kind: Kind) -> bool {
    matches!(kind, Kind::Word(word) if REQUESTS.contains(&word))
}

/// The table: which kinds each place takes.
fn takes(site: Site, kind: Kind) -> bool {
    use Kind::*;
    match site {
        Site::Read => matches!(kind, Prop | State | Derive | Parameter | Fact | Resource | Mutation),
        Site::Call => matches!(kind, Function | Shape),
        Site::Line => matches!(kind, Action | Prop | Told) || is_request(kind),
        Site::Assign => kind == State,
        Site::Into => kind == Mutation,
        Site::Fill => kind == Action || is_request(kind),
        // A task names an action of the root, and no request.
        Site::Schedule => kind == Action,
        Site::Pending => kind == Mutation,
        Site::Type => kind == Shape || matches!(kind, Word(word) if TYPE_WORDS.contains(&word)),
        // A boolean is wanted.
        Site::When => matches!(kind, Prop | State | Derive | Fact | Resource),
    }
}

/// Whether a place takes a word of its namespace, and so reads a word as
/// one before any declared name.
fn reads_words(site: Site) -> bool {
    // A read, a `when`, a call and a task's schedule all read the words of
    // their namespace first (`exit` / `exit()` / `change(exit)` are the
    // request, refused as one), though they take none of them.
    matches!(site, Site::Read | Site::When | Site::Call | Site::Schedule) || words().any(|word| takes(site, Kind::Word(word)))
}

/// A word a library the compiler ships declares at its top, with the
/// kind of that declaration and the library's path, where the place takes
/// that kind: a file that does not bring it in lacks it (`use.missing`).
fn shipped(site: Site, kind: Kind) -> Option<(Kind, String)> {
    use primer_compile::syntax::Declaration;
    let Kind::Word(word) = kind else { return None };
    primer_compile::library::LIBRARIES.iter().find_map(|&(path, text)| {
        primer_compile::read(text).file.declarations.iter().find_map(|declaration| {
            let (name, declared) = match declaration {
                Declaration::Component(declared) => (&declared.name, Kind::Component),
                Declaration::Shape(declared) => (&declared.name, Kind::Shape),
                Declaration::Enum(declared) => (&declared.name, Kind::Shape),
                Declaration::TypeAlias(declared) => (&declared.name, Kind::Shape),
                Declaration::Resource(declared) => (&declared.name, Kind::Resource),
                Declaration::Send(declared) => (&declared.name, if declared.answer.is_some() { Kind::Answered } else { Kind::Told }),
                Declaration::Function(declared) => (&declared.name, Kind::Function),
                Declaration::Derive(declared) => (&declared.name, Kind::Fact),
                Declaration::Operation(_) | Declaration::Style(_) | Declaration::Theme(_) | Declaration::Font(_) | Declaration::Keyframes(_) | Declaration::Haptic(_) | Declaration::Event(_) | Declaration::Tag(_) => return None,
            };
            (name.text == word && takes(site, declared)).then(|| (declared, path.to_string()))
        })
    })
}

/// The refusal a place gives a name of a kind it does not take. A type
/// word where a value is written is a name nothing there has.
fn refused_as(site: Site, kind: Kind) -> &'static str {
    if shipped(site, kind).is_some() {
        return "use.missing";
    }
    if site == Site::Call && kind == Kind::Word("map") {
        // `map` is also a built-in call (`map(xs, x => …)`), so `map()` is
        // refused for its arguments rather than as an unknown name.
        return "syntax.expected";
    }
    if site != Site::Type && !in_values(kind) {
        return "name.unknown";
    }
    if let (Kind::Word(_), Site::Into) = (kind, site) {
        // Where a mutation is named, a word is a name nothing there has.
        return "name.unknown";
    }
    match site {
        Site::Assign => "action.not_state",
        Site::Type => "type.unknown",
        Site::Pending => "pending.argument",
        // A send with an answer type, written as a line of its own: its
        // answer has nowhere to land.
        Site::Line if kind == Kind::Answered => "send.no_mutation",
        // A mutation is a value, of a type other than the boolean this
        // place takes.
        Site::When if kind == Kind::Mutation => "type.mismatch",
        // A request where a task's action is named.
        Site::Schedule if is_request(kind) => "task.action",
        _ => "name.wrong_role",
    }
}

/// Whether a line writes a name that means a value the action receives,
/// where a state of its component has the same name: the value hides the
/// state, and the place is refused saying so (`name.hides_state`), not as
/// any other name an action does not write.
fn hides_state(cell: Cell) -> bool {
    cell.site == Site::Assign && cell.means() == Kind::Parameter && cell.other == Some(Kind::State)
}

/// What a refusal's message says the name is.
fn phrase(site: Site, kind: Kind) -> String {
    let phrase = match kind {
        Kind::Prop => "a prop",
        Kind::State => "a state",
        Kind::Derive => "a derive",
        Kind::Parameter => "a value this receives",
        Kind::Action => "an action",
        Kind::Component => "a component",
        // Where a boolean is wanted, a mutation is refused by its type.
        Kind::Mutation if site == Site::When => "Pong",
        Kind::Shape => "a shape",
        Kind::Function => "a function",
        Kind::Resource => "a resource",
        Kind::Answered if site == Site::Line => "has an answer type",
        Kind::Answered => "a send with an answer type",
        Kind::Told => "a send with no answer type",
        Kind::Mutation => "a mutation",
        Kind::Fact => "a fact",
        Kind::Word(word) => return format!("`{word}`"),
    };
    phrase.to_string()
}

/// Whether a value an action receives can be in reach at a place: only
/// in an action.
fn in_action(site: Site) -> bool {
    matches!(site, Site::Read | Site::Call | Site::Line | Site::Assign | Site::Into | Site::Pending)
}

/// A name of `kind` written at `site`, with a thing of `other` of the
/// same name in a scope as far out or further.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    kind: Kind,
    site: Site,
    other: Option<Kind>,
}

impl Cell {
    /// The word the thing of `kind` is named, when it is named one.
    fn word(self) -> Option<&'static str> {
        match self.other {
            Some(Kind::Word(word)) => Some(word),
            _ => None,
        }
    }

    /// Whether the thing declared is refused for its name.
    fn reserved(self) -> bool {
        self.word().is_some_and(|word| reserved(self.kind, word))
    }

    fn name(self) -> &'static str {
        match (self.kind, self.other) {
            (Kind::Word(word), _) | (_, Some(Kind::Word(word))) => word,
            _ => "thing",
        }
    }

    /// Two things of one scope: of one component, or of one file.
    fn twice(self) -> bool {
        self.word().is_none() && self.other.is_some_and(|other| level(other) == level(self.kind))
    }

    /// What the name means by the one rule: the innermost binding, or
    /// in one scope the one written first.
    ///
    /// A thing named like a word: at a place that takes words, a word of
    /// the place's namespace means itself, whatever is declared; a place
    /// that takes only declared names reads the thing, which is refused
    /// for its name where it is declared. A word of the other namespace is
    /// not seen, so the name means the thing if the place's namespace holds
    /// it.
    fn means(self) -> Kind {
        let here = |kind: Kind| if self.site == Site::Type { in_types(kind) } else { in_values(kind) };
        match self.other {
            Some(Kind::Word(name)) => {
                if (here(Kind::Word(name)) && reads_words(self.site)) || !here(self.kind) { Kind::Word(name) } else { self.kind }
            }
            Some(other) if self.twice() => first_written(other, self.kind),
            // Where a type is written, a name only values have is not seen.
            Some(other) if self.site == Site::Type && !in_types(self.kind) && in_types(other) => other,
            _ => self.kind,
        }
    }
}

/// Of two things of one scope, `earlier` added to the program first, the
/// one the checker keeps: the one written first.
fn first_written(earlier: Kind, later: Kind) -> Kind {
    // The order things are written in the program below.
    let rank = |kind: Kind| match kind {
        Kind::Prop => 0,
        Kind::Component => 3,
        _ => 2,
    };
    if rank(later) < rank(earlier) { later } else { earlier }
}

/// Every cell: each kind alone at each place; with each other kind the
/// place takes in a scope as far out or further; and named like each word
/// where the place takes the word or the kind.
fn cells() -> (Vec<Cell>, usize) {
    let kinds: Vec<Kind> = DECLARED.iter().copied().chain(words().map(Kind::Word)).collect();
    let mut cells = Vec::new();
    let mut out_of_reach = 0;
    for site in SITES {
        for &kind in &kinds {
            if kind == Kind::Parameter && !in_action(site) {
                out_of_reach += 1;
                continue;
            }
            cells.push(Cell { kind, site, other: None });
            if matches!(kind, Kind::Word(_)) {
                continue;
            }
            for &other in &DECLARED {
                if other != kind && takes(site, other) && level(other) >= level(kind) {
                    cells.push(Cell { kind, site, other: Some(other) });
                }
            }
            for word in words() {
                if takes(site, Kind::Word(word)) || takes(site, kind) {
                    cells.push(Cell { kind, site, other: Some(Kind::Word(word)) });
                }
            }
        }
    }
    (cells, out_of_reach)
}

#[derive(Default)]
struct Parts {
    top: Vec<String>,
    props: Vec<String>,
    members: Vec<String>,
    after: Vec<String>,
}

/// Declares a thing of `kind` named `name`. A type written with it is
/// read where types are, so a thing named `boolean` is still declared a
/// `boolean`.
fn declare(kind: Kind, name: &str, site: Site, parts: &mut Parts) {
    let (ty, value) = ("boolean", "true");
    let field = "option<string>";
    match kind {
        Kind::Prop => {
            let ty = if site == Site::Line { "action" } else { ty };
            parts.props.push(format!("    {name}: {ty}"));
        }
        Kind::State => parts.members.push(format!("  state {name} = true\n")),
        Kind::Derive => parts.members.push(format!("  derive {name} = true\n")),
        // Written where the place's action is.
        Kind::Parameter | Kind::Word(_) => {}
        Kind::Action => parts.members.push(format!("  action {name}\n    done = true\n")),
        Kind::Component => parts.after.push(format!("component {name}\n")),
        Kind::Shape => parts.top.push(format!("shape {name}\n  id: {field}\n")),
        Kind::Function => parts.top.push(format!("fn {name}(): {ty} = {value}\n")),
        // A `server` resource: a task's `when` that reads one keeps its
        // timer (`task.device_timer` is of a `client` one).
        Kind::Resource => parts.top.push(format!("resource {name}: {ty}  needs server\n")),
        Kind::Answered => parts.top.push(format!("send {name}(): Pong  needs client\n")),
        Kind::Told => parts.top.push(format!("send {name}()  needs server\n")),
        Kind::Mutation => parts.members.push(format!("  mutation {name}: Pong\n")),
        Kind::Fact => parts.top.push(format!("derive {name} = true\n")),
    }
}

/// What a name meaning `kind` is written with at `site`.
fn arguments(site: Site, kind: Kind) -> &'static str {
    match (site, kind) {
        (Site::Call, _) => "()",
        (Site::Line, Kind::Answered | Kind::Told) => "()",
        (Site::Type, Kind::Word("map")) => "(enum<\"key_a\", \"key_b\">, number)",
        (Site::Type, Kind::Word("enum")) => "<\"low\", \"high\">",
        _ => "",
    }
}

/// Marks where the name is written at the place.
const MARK: char = '\u{1}';

struct Program {
    main: String,
    /// Where the name is written at the place: its line and column.
    at: (u32, u32),
}

fn program(cell: Cell) -> Program {
    let name = cell.name();
    let mut parts = Parts::default();
    // The other first, so that of two things of one scope it is written
    // first where the program's order allows.
    for kind in cell.other.into_iter().chain([cell.kind]) {
        declare(kind, name, cell.site, &mut parts);
    }
    let means = cell.means();
    let written = format!("{MARK}{name}{}", arguments(cell.site, means));
    let receives = cell.kind == Kind::Parameter;
    let params = if receives { format!("({name}: boolean)") } else { String::new() };
    let mut fill = "leave".to_string();
    let value = |expr: String, parts: &mut Parts| {
        if receives {
            parts.members.push(format!("  action site{params}\n    if {expr}\n      done = true\n"));
        } else {
            parts.members.push(format!("  derive d = {expr}\n"));
        }
    };
    let action = |line: String| format!("  action site{params}\n    {line}\n");
    match cell.site {
        Site::Read | Site::Call => value(written, &mut parts),
        Site::Pending => value(format!("pending({written})"), &mut parts),
        Site::Line => parts.members.push(action(written)),
        Site::Assign => parts.members.push(action(format!("{written} = true"))),
        Site::Into => parts.members.push(action(format!("send {written} = ping()"))),
        Site::Fill => fill = written,
        Site::Schedule => parts.members.push(format!("  task w  when done\n    change({written})\n")),
        // An action prop is never an option.
        Site::Type if means == Kind::Word("action") => parts.props.push(format!("    s: {written}")),
        Site::Type => parts.props.push(format!("    s: option<{written}>")),
        Site::When => parts.members.push(format!("  task w  when {written}\n    after(3d, leave)\n")),
    }
    let mut main = String::new();
    main.push_str("routes nav\n  home \"/home\"\nshape Pong\n  ok: boolean\nsend ping(): Pong  needs client\nevent client started()\n");
    for declared in &parts.top {
        main.push_str(declared);
    }
    main.push_str("component App\n");
    if !parts.props.is_empty() {
        main.push_str("  props\n");
        for prop in &parts.props {
            main.push_str(prop);
            main.push('\n');
        }
    }
    main.push_str("  on started\n    leave\n");
    main.push_str("  state done = false\n");
    for member in &parts.members {
        main.push_str(member);
    }
    main.push_str("  action leave\n    done = true\n");
    main.push_str(&format!("  view\n    for e in stack(nav) key=e.id\n      Home(close={fill})\n"));
    main.push_str("\ncomponent Home\n  props\n    close: action\n");
    for declared in &parts.after {
        main.push('\n');
        main.push_str(declared);
    }
    let offset = main.find(MARK).expect("the place is written");
    let before = &main[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    main.remove(offset);
    Program { main, at: (u32::try_from(line).unwrap(), u32::try_from(column).unwrap()) }
}

/// How what a place resolved to is written back ([`probe`]) when it
/// means `kind`.
fn tag(site: Site, kind: Kind, name: &str) -> String {
    match kind {
        Kind::Prop if site == Site::Line => format!("prop:{name}()"),
        Kind::Prop => format!("prop:{name}"),
        Kind::State if site == Site::Assign => format!("state:{name} = true"),
        Kind::State => format!("state:{name}"),
        Kind::Derive => format!("derive:{name}"),
        Kind::Parameter => "parameter:0".to_string(),
        Kind::Fact => format!("fact:{name}"),
        Kind::Resource => format!("resource:{name}"),
        Kind::Function => format!("fn:{name}()"),
        Kind::Shape if site == Site::Type => format!("shape:{name}"),
        Kind::Shape => format!("{name}(id=none)"),
        Kind::Mutation if site == Site::Pending => format!("pending({name})"),
        Kind::Mutation if site == Site::Into => format!("send mutation:{name} = ping()"),
        Kind::Mutation => format!("mutation:{name}"),
        Kind::Answered => format!("extern:{name}()"),
        Kind::Told => format!("send:{name}()"),
        Kind::Action => format!("action:{name}"),
        Kind::Component => format!("component:{name}"),
        Kind::Word(word) => word.to_string(),
    }
}

fn type_written(program: &Checked, ty: &Ty) -> String {
    match ty {
        Ty::Optional(inner) => type_written(program, inner),
        Ty::Enum(id) => {
            let values: Vec<String> = program.written(*id).iter().map(|value| format!("{value:?}")).collect();
            format!("enum<{}>", values.join(", "))
        }
        Ty::Shape(id) => format!("shape:{}", program.shapes[id.0].name.text),
        Ty::TaggedEnum(id) => format!("enum:{}", program.tagged_enums[id.0].name.text),
        Ty::Number => "number".to_string(),
        Ty::Boolean => "boolean".to_string(),
        Ty::Text => "string".to_string(),
        Ty::Duration => "duration".to_string(),
        Ty::Moment => "moment".to_string(),
        Ty::Action(_) => "action".to_string(),
        Ty::Map { .. } => "map".to_string(),
        other => format!("{other:?}"),
    }
}

/// What the place resolved to, written back from the checked program.
fn probe(site: Site, program: &Checked) -> String {
    let app: &ComponentDecl = program.components.iter().find(|component| component.root).expect("a root");
    let steps = || {
        app.actions
            .iter()
            .find(|action| action.name.text == "site")
            .map(|action| support::show_steps(program, app, &action.steps).join("; "))
            .unwrap_or_default()
    };
    let derived = app.derives.iter().find(|derive| derive.name.text == "d");
    match site {
        Site::Read | Site::Call | Site::Pending => match derived {
            Some(derive) => support::show(program, app, &derive.value),
            None => steps(),
        },
        Site::Line | Site::Assign | Site::Into => steps(),
        Site::Fill => app
            .router
            .iter()
            .flat_map(|router| &router.routes)
            .find(|route| route.name.text == "home")
            .map(|route| route.fills.iter().map(|fill| support::show_fill(program, app, fill)).collect::<Vec<_>>().join("; "))
            .unwrap_or_default(),
        Site::Schedule => app.tasks.first().map(|task| format!("action:{}", app.actions[task.action].name.text)).unwrap_or_default(),
        Site::When => app.tasks.first().map(|task| support::show(program, app, &task.when)).unwrap_or_default(),
        Site::Type => app.props.iter().find(|prop| prop.name.text == "s").map(|prop| type_written(program, &prop.ty)).unwrap_or_default(),
    }
}

fn shown(refusals: &[Refusal]) -> String {
    let shown: Vec<String> = refusals
        .iter()
        .map(|refusal| format!("{} at {}:{}:{} {:?}", refusal.id, refusal.file, refusal.at.start.line, refusal.at.start.column, refusal.message))
        .collect();
    shown.join(" | ")
}

/// A word a shipped library declares, written where the place takes its
/// kind, judged by the refusal's fields and never its prose: one
/// `use.missing` at the place and nothing else refused; its edit puts in
/// one line, the `use` of the word from the library, and takes nothing
/// out; it names no other place, as no `use` reads the library; and once
/// the edit is in place the refusal is gone ([`support::run_edit`]).
fn judge_shipped(files: &[(&str, &str)], rest: &[&Refusal], (line, column): (u32, u32), word: &str, library: &str) -> Result<(), String> {
    let found = || rest.iter().map(|refusal| format!("{refusal:?}")).collect::<Vec<_>>().join(" | ");
    let [only] = rest else { return Err(format!("expected one use.missing at {line}:{column}, found {}", found())) };
    if only.id != "use.missing" || only.file != "main" || only.at.start.line != line || only.at.start.column != column {
        return Err(format!("expected use.missing at {line}:{column}, found {}", found()));
    }
    let Some(edit) = &only.write else { return Err(format!("expected an edit, found {}", found())) };
    let wanted = format!("use {word} from \"{library}\"");
    if edit.at.start != edit.at.end || edit.text.matches('\n').count() != 1 || edit.text.trim_matches('\n') != wanted {
        return Err(format!("expected an edit that puts in `{wanted}`, found {edit:?}"));
    }
    if !only.also.is_empty() {
        return Err(format!("expected no other place, found {:?}", only.also));
    }
    support::run_edit(files, only, |files| primer_compile::check(files, "main"));
    Ok(())
}

/// Checks one cell against the one rule. `Err` says how it differs.
fn judge(cell: Cell) -> Result<(), String> {
    let written = program(cell);
    let files = [("main.pr", written.main.as_str())];
    let means = cell.means();
    let taken = takes(cell.site, means);
    let result = support::checked_times(&files, "main", 2);
    let (line, column) = written.at;
    if let (Some(word), true) = (cell.word(), cell.reserved()) {
        // Refused where it is declared, and the place reads the word, or
        // refuses it as the word it is.
        let Err(Refused { refusals, .. }) = result else {
            return Err(format!("expected name.reserved naming `{word}`, and it checked clean"));
        };
        let named = format!("`{word}` is a word of the language");
        let reserved = refusals.iter().filter(|refusal| refusal.id == "name.reserved" && refusal.message.contains(&named)).count();
        let at_place = |refusal: &&Refusal| refusal.file == "main" && refusal.at.start.line == line && refusal.at.start.column == column;
        let others: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id != "name.reserved").collect();
        if reserved == 0 || others.iter().any(|refusal| taken || !at_place(refusal)) {
            return Err(format!("expected name.reserved naming `{word}`{}, found {}", if taken { " only" } else { ", and the place's refusal" }, shown(&refusals)));
        }
        return Ok(());
    }
    let refusals = match result {
        Ok(checked) => {
            if cell.twice() {
                return Err("expected name.declared_twice, and it checked clean".to_string());
            }
            if !taken {
                let resolved = probe(cell.site, &checked);
                return Err(format!("expected {} naming {}, and it checked clean as {resolved}", refused_as(cell.site, means), phrase(cell.site, means)));
            }
            let found = support::placeholders(&checked);
            if !found.is_empty() {
                return Err(format!("clean, and not whole: {found:?}"));
            }
            let resolved = probe(cell.site, &checked);
            let expected = tag(cell.site, means, cell.name());
            if !resolved.contains(&expected) {
                return Err(format!("clean, and the place means {resolved}, not {expected}"));
            }
            return Ok(());
        }
        Err(refused) => refused.refusals,
    };
    let (twice, rest): (Vec<&Refusal>, Vec<&Refusal>) = refusals.iter().partition(|refusal| refusal.id == "name.declared_twice");
    if cell.twice() != !twice.is_empty() {
        return Err(format!("name.declared_twice expected: {}, found {}", cell.twice(), shown(&refusals)));
    }
    if taken {
        if !rest.is_empty() {
            return Err(format!("expected {}, found {}", if cell.twice() { "only name.declared_twice" } else { "clean" }, shown(&refusals)));
        }
        return Ok(());
    }
    if let (Some((_, library)), Kind::Word(word)) = (shipped(cell.site, means), means) {
        return judge_shipped(&files, &rest, (line, column), word, &library);
    }
    let (id, wanted) = if hides_state(cell) {
        ("name.hides_state", "a state of the same name is hidden".to_string())
    } else {
        (refused_as(cell.site, means), phrase(cell.site, means))
    };
    let right = |refusal: &&Refusal| {
        refusal.file == "main"
            && refusal.at.start.line == line
            && refusal.at.start.column == column
            && refusal.id == id
            && refusal.message.contains(&wanted)
    };
    if rest.is_empty() || !rest.iter().all(right) {
        return Err(format!("expected {id} at {line}:{column} naming {wanted}, found {}", shown(&refusals)));
    }
    Ok(())
}

#[test]
fn a_name_means_its_innermost_binding_at_every_place() {
    let (cells, out_of_reach) = cells();
    let mut failures = Vec::new();
    let (mut clean, mut refused, mut twice, mut reserved) = (0, 0, 0, 0);
    for &cell in &cells {
        if cell.reserved() {
            reserved += 1;
        } else if cell.twice() {
            twice += 1;
        } else if takes(cell.site, cell.means()) {
            clean += 1;
        } else {
            refused += 1;
        }
        if let Err(why) = judge(cell) {
            failures.push(format!("{:?} at {:?}, with {:?}: {why}\n{}", cell.kind, cell.site, cell.other, program(cell).main));
        }
    }
    let _ = writeln!(
        std::io::stderr(),
        "{} cells ({clean} clean, {refused} refused, {twice} declared twice, {reserved} reserved); {out_of_reach} with no scope a value received can be in; {} failed",
        cells.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "{} of {} cells differ from the one rule:\n\n{}", failures.len(), cells.len(), failures.join("\n\n"));
}

#[test]
fn the_reported_findings_are_cells() {
    let (cells, _) = cells();
    // A value an action receives, named like a request, run as a line: its
    // name is refused.
    let line = Cell { kind: Kind::Parameter, site: Site::Line, other: Some(Kind::Word("exit")) };
    assert!(line.reserved());
    // A state named `action` or `map`, beside a prop of that type: the
    // type is the word's, and the state a value.
    let action = Cell { kind: Kind::State, site: Site::Type, other: Some(Kind::Word("action")) };
    let map = Cell { kind: Kind::State, site: Site::Type, other: Some(Kind::Word("map")) };
    for cell in [action, map] {
        assert!(!cell.reserved() && cell.means() == Kind::Word(cell.name()) && takes(cell.site, cell.means()));
    }
    // A send into a mutation is a line of an action: what the action
    // receives is in reach, and a value it receives of the mutation's name
    // hides the mutation.
    assert!(in_action(Site::Into));
    let into = Cell { kind: Kind::Parameter, site: Site::Into, other: Some(Kind::Mutation) };
    assert!(into.means() == Kind::Parameter && !takes(into.site, into.means()));
    // A send with an answer type named `app`, which a test could not
    // answer, since a step that begins `app` is a step of its own: its name
    // is refused. A state named `app` is any other name.
    let app = Cell { kind: Kind::Answered, site: Site::Line, other: Some(Kind::Word("app")) };
    assert!(app.reserved());
    let state = Cell { kind: Kind::State, site: Site::Read, other: Some(Kind::Word("app")) };
    assert!(!state.reserved() && state.means() == Kind::State);
    // No place takes a send with an answer type by its name alone (a
    // line refuses it, and a send into a mutation names its callee), so
    // `app` is judged as a declaration, not walked as a cell.
    for cell in [line, action, map, into, app, state] {
        assert!(cell == app || cells.contains(&cell), "{cell:?} is not a cell");
        if let Err(why) = judge(cell) {
            panic!("{cell:?}: {why}\n{}", program(cell).main);
        }
    }
}
