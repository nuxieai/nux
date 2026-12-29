//! The programs of the accept fixture (`fixtures/still_compiles`): every
//! operator and form of expression the grammar has, up to two deep, over
//! a small set of typed values in reach, each written at every kind of
//! place that does or does not set a type.
//!
//! - [`program`] writes one program from a place, a type and an
//!   expression: the one builder the generator and the test share, so a
//!   line of the fixture names its program exactly.
//! - [`generate`] makes the candidate programs and keeps those the
//!   compiler it is built with accepts, each with the work its check
//!   spent. It was run once against the compiler on `main`, and its
//!   output is the fixture.
//!
//! The values in reach are a function's parameters, or a component's
//! resources: the same names in both. A value two deep is built from a
//! value one deep that stands for each kind of value one deep (one per
//! form and the types it is accepted as), so the count stays small.
#![allow(dead_code)]

use primer_compile::checked::{Checked, EnumId, Key, Ty};
use primer_compile::refusals::Refused;
use primer_compile::{Header, check_with_work, compile_with_tests};

pub const HEADER: Header<'static> = Header { app: "app", experience: "still", version: 1 };

/// The kinds of place: what sets the type, or that nothing does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// What a function gives: `fn probe(…): T = E`.
    Return,
    /// A function's argument: `take(E)`, where `take` takes a `T`.
    Argument,
    /// A condition: `E ? 1 : 2`, `E` in brackets when it is a choice
    /// itself.
    Condition,
    /// A template's part: `` `v ${E}` ``.
    Template,
    /// A list's item: `[E]`, where the list is a `T[]`.
    Item,
    /// Both branches of an `if`, where the `if` is a `T`.
    If,
    /// Both cases of a `match` on an `option<number>`, `case none` and
    /// `case some(c)`, where the `match` is a `T`.
    Match,
    /// A component's derive, which declares no type.
    Derive,
    /// A component's state, declared a `T`.
    State,
}

pub const PLACES: [Place; 9] =
    [Place::Return, Place::Argument, Place::Condition, Place::Template, Place::Item, Place::If, Place::Match, Place::Derive, Place::State];

impl Place {
    pub fn name(self) -> &'static str {
        match self {
            Place::Return => "return",
            Place::Argument => "argument",
            Place::Condition => "condition",
            Place::Template => "template",
            Place::Item => "item",
            Place::If => "if",
            Place::Match => "match",
            Place::Derive => "derive",
            Place::State => "state",
        }
    }

    pub fn from_name(name: &str) -> Option<Place> {
        PLACES.into_iter().find(|place| place.name() == name)
    }

    /// Whether the place sets a type, written in the program.
    pub fn typed(self) -> bool {
        matches!(self, Place::Return | Place::Argument | Place::Item | Place::If | Place::Match | Place::State)
    }
}

/// The types a typed place is declared with: each kind of value in
/// reach, lists of them, and each of those that may be `none`.
pub const TYPES: [&str; 32] = [
    "number",
    "string",
    "boolean",
    "moment",
    "duration",
    "enum<\"standard\", \"premium\">",
    "Pair",
    "number[]",
    "string[]",
    "boolean[]",
    "duration[]",
    "moment[]",
    "enum<\"standard\", \"premium\">[]",
    "Pair[]",
    "number[][]",
    "map(enum<\"standard\", \"premium\">, number)",
    "option<number>",
    "option<string>",
    "option<boolean>",
    "option<moment>",
    "option<duration>",
    "option<enum<\"standard\", \"premium\">>",
    "option<Pair>",
    "option<number[]>",
    "option<string[]>",
    "option<boolean[]>",
    "option<duration[]>",
    "option<moment[]>",
    "option<enum<\"standard\", \"premium\">[]>",
    "option<Pair[]>",
    "option<number[][]>",
    "option<map(enum<\"standard\", \"premium\">, number)>",
];

/// The values in reach, with their types.
pub const IN_REACH: [(&str, &str); 16] = [
    ("n", "number"),
    ("t", "string"),
    ("b", "boolean"),
    ("m", "moment"),
    ("d", "duration"),
    ("nq", "option<number>"),
    ("tq", "option<string>"),
    ("bq", "option<boolean>"),
    ("mq", "option<moment>"),
    ("dq", "option<duration>"),
    ("e", "enum<\"standard\", \"premium\">"),
    ("eq", "option<enum<\"standard\", \"premium\">>"),
    ("xs", "number[]"),
    ("p", "Pair"),
    ("pq", "option<Pair>"),
    ("mp", "map(enum<\"standard\", \"premium\">, number)"),
];

/// What every program declares: a shape. Its enum is written in place, so
/// `"standard"` takes its type from its place.
const DECLARED: &str = "shape Pair\n  a: number\n  s: option<string>\n";

/// The one program for `expr` at `place`, the place declared `ty` when
/// it sets a type.
pub fn program(place: Place, ty: &str, expr: &str) -> String {
    let parameters: Vec<String> = IN_REACH.iter().map(|(name, ty)| format!("{name}: {ty}")).collect();
    let parameters = parameters.join(", ");
    let function = |ty: &str, body: &str| format!("{DECLARED}fn probe({parameters}): {ty} ={body}\ncomponent App\n");
    match place {
        Place::Return => function(ty, &format!(" {expr}")),
        Place::Argument => format!("{DECLARED}fn take(x: {ty}): boolean = true\nfn probe({parameters}): boolean = take({expr})\ncomponent App\n"),
        Place::Condition => function("number", &format!(" {} ? 1 : 2", condition(expr))),
        Place::Template => function("string", &format!(" `v ${{{expr}}}`")),
        Place::Item => function(&format!("{ty}[]"), &format!(" [{expr}]")),
        Place::If => function(ty, &format!(" b ? {expr} : {expr}")),
        Place::Match => function(ty, &format!("\n  match (b ? some(1) : none) {{ case none => {expr}, case some(c) => {expr} }}")),
        Place::Derive | Place::State => {
            let resources: String = IN_REACH.iter().map(|(name, ty)| format!("resource {name}: {ty}  needs client\n")).collect();
            let line = if place == Place::Derive { format!("  derive v = {expr}\n") } else { format!("  state v: {ty} = {expr}\n") };
            format!("{DECLARED}{resources}component App\n{line}")
        }
    }
}

/// Whether `text` compiles, and the work its check spent.
pub fn verdict(text: &str) -> (Result<(), Refused>, u64) {
    let files = [("main.pr", text)];
    let (checked, work) = check_with_work(&files, "main");
    let compiled = match checked {
        Ok(_) => compile_with_tests(&files, "main", &HEADER).map(|_| ()),
        Err(refused) => Err(refused),
    };
    (compiled, work.spent)
}

/// One accepted program: its place, the type the place is declared with
/// (`-` where it sets none), the expression, and the work its check
/// spent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub place: Place,
    pub ty: String,
    pub expr: String,
    pub work: u64,
}

impl Accepted {
    pub fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}", self.place.name(), self.ty, self.work, self.expr)
    }

    pub fn parse(line: &str) -> Option<Accepted> {
        let mut fields = line.splitn(4, '\t');
        let place = Place::from_name(fields.next()?)?;
        let ty = fields.next()?.to_string();
        let work = fields.next()?.parse().ok()?;
        let expr = fields.next()?.to_string();
        Some(Accepted { place, ty, expr, work })
    }

    pub fn program(&self) -> String {
        program(self.place, &self.ty, &self.expr)
    }
}

/// The operators, as written.
pub const OPERATORS: [&str; 13] = ["or", "and", "==", "!=", "<", "<=", ">", ">=", "+", "-", "*", "/", "%"];

/// The values one deep is built from: each value in reach, a literal of
/// each kind, and the values that take their type from their place.
const LEAVES: [&str; 22] = [
    "n", "t", "b", "m", "d", "nq", "tq", "bq", "mq", "dq", "e", "eq", "xs", "p", "pq", "mp", "1", "\"s\"", "true", "2s", "none", "[]",
];

/// The values beside one: a smaller set, every kind of type once.
const BESIDE: [&str; 12] = ["n", "t", "b", "m", "d", "nq", "e", "xs", "p", "none", "[]", "\"standard\""];

/// The values beside one two deep.
const BESIDE_DEEP: [&str; 4] = ["n", "m", "d", "none"];

/// `expr` as a condition of `? :`: in brackets when it is a choice
/// itself, a ` ? ` outside every bracket and text, so the condition
/// stays the whole of it.
fn condition(expr: &str) -> String {
    let bytes = expr.as_bytes();
    let (mut depth, mut text, mut chosen) = (0usize, false, false);
    // unmetered: a test's own source, read once.
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'"' => text = !text,
            b'(' | b'[' if !text => depth += 1,
            b')' | b']' if !text => depth = depth.saturating_sub(1),
            b'?' if !text && depth == 0 => chosen |= at > 0 && bytes[at - 1] == b' ' && bytes.get(at + 1) == Some(&b' '),
            _ => {}
        }
    }
    if chosen { format!("({expr})") } else { expr.to_string() }
}

/// Writes `inner` as a part: in parentheses unless it is one word.
fn part(inner: &str) -> String {
    if inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '"') { inner.to_string() } else { format!("({inner})") }
}

/// Every form around the parts it is handed, with the form's name: a
/// value with one part `x` (from `parts`) and, for forms with two, each
/// value beside it from `beside` on either side.
fn forms(parts: &[String], beside: &[&str], out: &mut Vec<(&'static str, String)>) {
    for x in parts {
        let x = part(x);
        out.push(("not", format!("not {x}")));
        out.push(("negative", format!("-{x}")));
        // Each operator is a form of its own, so a value two deep is built
        // on each (a moment less an `if` of moments, a sum on a `match`).
        for operator in OPERATORS {
            out.push((operator, format!("{x} {operator} {x}")));
            for y in beside {
                out.push((operator, format!("{x} {operator} {y}")));
                out.push((operator, format!("{y} {operator} {x}")));
            }
        }
        out.push(("if", format!("b ? {x} : {x}")));
        for y in beside {
            out.push(("if", format!("b ? {x} : {y}")));
            out.push(("if", format!("b ? {y} : {x}")));
        }
        out.push(("if", format!("{x} ? 1 : 2")));
        out.push(("field", format!("{x}.a")));
        out.push(("field", format!("{x}.s")));
        out.push(("some", format!("some({x})")));
        out.push(("match", format!("match {x} {{ case some(v) => v, case none => 1 }}")));
        out.push(("index", format!("first({x})")));
        out.push(("index", format!("{x}.at(0)")));
        out.push(("index", format!("{x}[\"standard\"]")));
        out.push(("index", format!("xs.at({x})")));
        out.push(("index", format!("mp[{x}]")));
        out.push(("call", format!("Pair(a={x})")));
        out.push(("call", format!("Pair(a=1, s={x})")));
        out.push(("list", format!("[{x}]")));
        for y in beside {
            out.push(("list", format!("[{x}, {y}]")));
            out.push(("list", format!("[{y}, {x}]")));
        }
        out.push(("template", format!("`${{{x}}}`")));
    }
}

/// The candidates and what came of them.
pub struct Generated {
    /// Every program checked.
    pub programs: usize,
    /// The expressions written, one deep and two deep.
    pub one_deep: usize,
    pub two_deep: usize,
    /// The programs accepted.
    pub accepted: Vec<Accepted>,
}

/// A type as an author writes it, when one can be.
fn written(ty: &Ty, checked: &Checked) -> Option<String> {
    Some(match ty {
        Ty::Number => "number".to_string(),
        Ty::Boolean => "boolean".to_string(),
        Ty::Text => "string".to_string(),
        Ty::Duration => "duration".to_string(),
        Ty::Moment => "moment".to_string(),
        Ty::Enum(id) => enum_written(checked, *id)?,
        Ty::Shape(id) => checked.shapes.get(id.0)?.name.text.clone(),
        Ty::TaggedEnum(id) => checked.tagged_enums.get(id.0)?.name.text.clone(),
        Ty::List(inner) => format!("{}[]", written(inner, checked)?),
        Ty::Optional(inner) => format!("option<{}>", written(inner, checked)?),
        Ty::Map { key: Key::Enum(id), value } => format!("map({}, {})", enum_written(checked, *id)?, written(value, checked)?),
        _ => return None,
    })
}

/// An enum as an author writes it: `enum<"a", "b">`.
fn enum_written(checked: &Checked, id: EnumId) -> Option<String> {
    let members: Vec<String> = checked.enums.get(id.written)?.values.iter().map(|member| format!("{member:?}")).collect();
    Some(format!("enum<{}>", members.join(", ")))
}

/// The types a typed place is declared with for `expr`: the type a
/// derive gives it, or where a derive refuses it (as it does a value
/// that takes its type from its place), the first two types of [`TYPES`]
/// a function may give it as. And whether a derive took it.
fn types_for(expr: &str, programs: &mut usize, accepted: &mut Vec<Accepted>) -> (Vec<String>, bool) {
    let text = program(Place::Derive, "-", expr);
    *programs += 1;
    let files = [("main.pr", text.as_str())];
    let (checked, work) = check_with_work(&files, "main");
    if let Ok(checked) = &checked {
        if compile_with_tests(&files, "main", &HEADER).is_ok() {
            accepted.push(Accepted { place: Place::Derive, ty: "-".to_string(), expr: expr.to_string(), work: work.spent });
        }
        let ty = checked.components.iter().flat_map(|component| &component.derives).find(|derive| derive.name.text == "v").map(|derive| &derive.ty);
        return (ty.and_then(|ty| written(ty, checked)).into_iter().collect(), true);
    }
    let mut out = Vec::new();
    for ty in TYPES {
        *programs += 1;
        if verdict(&program(Place::Return, ty, expr)).0.is_ok() {
            out.push(ty.to_string());
            if out.len() == 2 {
                break;
            }
        }
    }
    (out, false)
}

/// One expression at each place: a typed place with each type
/// [`types_for`] gives, and what a function gives also with that type's
/// optional; each other place once. What it accepted, in order, the
/// types it was placed with, whether a derive took it, and how many
/// programs it checked.
fn place_one(expr: &str) -> (Vec<Accepted>, (Vec<String>, bool), usize) {
    let mut programs = 0;
    let mut accepted = Vec::new();
    let (types, derived) = types_for(expr, &mut programs, &mut accepted);
    let mut placed: Vec<(Place, String)> = Vec::new();
    for place in PLACES {
        match place {
            Place::Derive => {}
            _ if !place.typed() => placed.push((place, "-".to_string())),
            _ => placed.extend(types.iter().map(|ty| (place, ty.clone()))),
        }
    }
    for ty in &types {
        let option = format!("option<{ty}>");
        if !ty.starts_with("option<") && !types.contains(&option) {
            placed.push((Place::Return, option));
        }
    }
    for (place, ty) in placed {
        programs += 1;
        let (compiled, work) = verdict(&program(place, &ty, expr));
        if compiled.is_ok() {
            accepted.push(Accepted { place, ty, expr: expr.to_string(), work });
        }
    }
    (accepted, (types, derived), programs)
}

/// Each expression at each place ([`place_one`]), on as many threads as
/// the machine has, the results in the order the expressions are given.
fn place_all(exprs: &[String], programs: &mut usize, accepted: &mut Vec<Accepted>) -> Vec<(Vec<String>, bool)> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from).clamp(1, 8);
    let chunk = exprs.len().div_ceil(threads).max(1);
    let results: Vec<Vec<(Vec<Accepted>, (Vec<String>, bool), usize)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = exprs.chunks(chunk).map(|part| scope.spawn(move || part.iter().map(|expr| place_one(expr)).collect())).collect();
        handles.into_iter().map(|handle| handle.join().expect("a thread of the generator")).collect()
    });
    let mut out = Vec::new();
    for (found, kind, count) in results.into_iter().flatten() {
        accepted.extend(found);
        out.push(kind);
        *programs += count;
    }
    out
}

/// Makes every candidate, checks each with the compiler this is built
/// with, and keeps those it accepts.
pub fn generate() -> Generated {
    let mut programs = 0;
    let mut accepted = Vec::new();
    // One deep: each leaf alone, and each form around each leaf.
    let mut one: Vec<(&'static str, String)> = LEAVES.iter().map(|leaf| ("leaf", leaf.to_string())).collect();
    let leaves: Vec<String> = LEAVES.iter().map(|leaf| leaf.to_string()).collect();
    forms(&leaves, &BESIDE, &mut one);
    let mut seen = std::collections::HashSet::new();
    one.retain(|(_, expr)| seen.insert(expr.clone()));
    let one_exprs: Vec<String> = one.iter().map(|(_, expr)| expr.clone()).collect();
    let kinds_of = place_all(&one_exprs, &mut programs, &mut accepted);
    // Two deep: each form around one value one deep for each kind of
    // value one deep there is (its form, the types it was placed with,
    // and whether a derive takes it). One accepted nowhere is left out.
    let mut kinds = std::collections::HashSet::new();
    let mut parts = Vec::new();
    for ((form, expr), kind) in one.iter().zip(kinds_of) {
        if *form == "leaf" || kind.0.is_empty() {
            continue;
        }
        if kinds.insert((*form, kind)) {
            parts.push(expr.clone());
        }
    }
    let mut two = Vec::new();
    forms(&parts, &BESIDE_DEEP, &mut two);
    two.retain(|(_, expr)| seen.insert(expr.clone()));
    let two_exprs: Vec<String> = two.into_iter().map(|(_, expr)| expr).collect();
    place_all(&two_exprs, &mut programs, &mut accepted);
    Generated { programs, one_deep: one_exprs.len(), two_deep: two_exprs.len(), accepted }
}
