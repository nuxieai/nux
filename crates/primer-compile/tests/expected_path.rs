//! What a place expects, said from the whole path down to the value. For
//! every path up to three parts deep over an item of a list, a branch of
//! an `if`, a case of a `match` and a field of a
//! shape written out, a value of the wrong type at the end of the path is
//! refused where it is written, carrying the parts from the nearest
//! declaration down to it, with that declaration as another place, and a
//! remedy of the place's own: of an item of a list where the value lies in
//! one, and otherwise of the declaration that sets its type. What each
//! remedy says to write is followed in `followed.rs`.
//!
//! A hint never refuses: an operator whose result is another type than its
//! parts hands what its place expects to no part as a requirement.

use primer_compile::refusals::{PathPart, Refused, Written};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "path", version: 1 };

fn compile(text: &str) -> Result<(), Refused> {
    compile_with_tests(&[("main.pr", text)], "main", &HEADER).map(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Item,
    Branch,
    Case,
    Field,
}

const PARTS: [Part; 4] = [Part::Item, Part::Branch, Part::Case, Part::Field];

/// A program whose function gives `"bad"` at the end of `path` (outermost
/// first) where a `number` is expected there, and what its refusal
/// carries: the parts from the nearest declaration down to the value, the
/// name that declaration declares, and the place whose remedy it gives.
struct Built {
    text: String,
    parts: Vec<PathPart>,
    owner: String,
    written: Written,
}

/// A value as a part of another: in parentheses unless it is the value
/// refused, so the refusal's place is the value's own.
fn grouped(value: &str) -> String {
    if value.starts_with('"') { value.to_string() } else { format!("({value})") }
}

fn build(path: &[Part]) -> Built {
    let (mut value, mut ty, mut default) = ("\"bad\"".to_string(), "number".to_string(), "1".to_string());
    let mut top = String::new();
    let mut parameters = vec!["flag: boolean".to_string()];
    let mut body = None;
    let (mut items, mut owner) = (0, "probe".to_string());
    let mut owner_set = false;
    // Innermost first.
    for (depth, part) in path.iter().rev().enumerate() {
        match part {
            Part::Item => {
                value = format!("[{value}]");
                ty = format!("{ty}[]");
                default = "[]".to_string();
                if !owner_set {
                    items += 1;
                }
            }
            Part::Branch => value = format!("flag ? {} : {default}", grouped(&value)),
            Part::Case => {
                parameters.push("maybe: option<number>".to_string());
                body = Some(format!("\n  match maybe {{ case none => {value}, case some(m) => {default} }}\n"));
            }
            Part::Field => {
                let shape = format!("W{depth}");
                top.push_str(&format!("shape {shape}\n  v: {ty}\n"));
                value = format!("{shape}(v={value})");
                default = format!("{shape}(v={default})");
                ty = shape;
                if !owner_set {
                    owner = "v".to_string();
                    owner_set = true;
                }
            }
        }
    }
    let body = body.unwrap_or_else(|| format!(" {value}\n"));
    let text = format!("{top}fn probe({}): {ty} ={body}component App\n", parameters.join(", "));
    // The parts below the innermost field, which declares the type there.
    let below = path.iter().rposition(|part| *part == Part::Field).map_or(0, |at| at + 1);
    let parts = path[below..]
        .iter()
        .map(|part| match part {
            Part::Item => PathPart::Item,
            Part::Branch => PathPart::Branch,
            Part::Case => PathPart::Case,
            Part::Field => unreachable!("below the innermost field"),
        })
        .collect();
    let written = if items > 0 {
        Written::ItemOf
    } else if owner_set {
        Written::SetField
    } else {
        Written::SetReturns
    };
    Built { text, parts, owner, written }
}

/// Every path up to three parts deep; a `match` is written on lines of
/// its own, so a case is only ever the outermost part.
fn paths() -> Vec<Vec<Part>> {
    let mut out: Vec<Vec<Part>> = PARTS.iter().map(|&part| vec![part]).collect();
    for _ in 1..3 {
        let longer: Vec<Vec<Part>> =
            out.iter().filter(|path| path.len() == out.last().map_or(0, Vec::len)).flat_map(|path| PARTS.iter().map(move |&part| [vec![part], path.clone()].concat())).collect();
        out.extend(longer);
    }
    out.retain(|path| !path.iter().skip(1).any(|part| *part == Part::Case));
    out
}

#[test]
fn a_value_off_its_path_names_the_type_there_and_proposes_no_declaration() {
    let mut failures = Vec::new();
    let all = paths();
    assert!(all.len() > 50, "{} paths", all.len());
    for path in &all {
        let built = build(path);
        let Err(refused) = compile(&built.text) else {
            failures.push(format!("{path:?}: compiles\n{}", built.text));
            continue;
        };
        let (line, column) = built
            .text
            .lines()
            .enumerate()
            .find_map(|(index, line)| line.find("\"bad\"").map(|at| (index + 1, line[..at].chars().count() + 1)))
            .expect("the value is written");
        let Some(refusal) = refused.refusals.iter().find(|refusal| refusal.at.start.line as usize == line && refusal.at.start.column as usize == column) else {
            failures.push(format!("{path:?}: nothing refused at the value: {:?}\n{}", refused.refusals.iter().map(|r| &r.message).collect::<Vec<_>>(), built.text));
            continue;
        };
        let mut wrong = Vec::new();
        if refusal.id != "type.mismatch" {
            wrong.push(format!("kind {}", refusal.id));
        }
        if refusal.path != built.parts {
            wrong.push(format!("carries the path {:?}, not {:?}", refusal.path, built.parts));
        }
        let names_owner = refusal.also.iter().any(|also| {
            let line = built.text.lines().nth(also.at.start.line as usize - 1).unwrap_or("");
            let named: String = line.chars().skip(also.at.start.column as usize - 1).take((also.at.end.column - also.at.start.column) as usize).collect();
            named == built.owner
        });
        if !names_owner {
            wrong.push(format!("has no other place at `{}`", built.owner));
        }
        if refusal.general() || refusal.written != Some(built.written) {
            wrong.push(format!("gives the remedy of {:?}, not {:?}", refusal.written, built.written));
        }
        let fix = refusal.fix.as_str();
        if !wrong.is_empty() {
            failures.push(format!("{path:?}: {}: {} / {fix}\n{}", wrong.join(", "), refusal.message, built.text));
        }
    }
    assert!(failures.is_empty(), "{} of {} paths:\n{}", failures.len(), all.len(), failures.join("\n"));
}

/// An operator whose result is another type than its parts, with an `if`
/// or a `match` among its parts, at a place that requires its result: the
/// reviewer's program and its family compile.
#[test]
fn a_hint_never_refuses() {
    let programs = [
        "fn elapsed(at: moment): duration = (true ? at : at) - at\ncomponent App\n",
        "fn elapsed(at: moment, flag: option<boolean>): duration =\n  match flag { case none => (true ? at : at) - at, case some(flag) => at - (flag ? at : at) }\ncomponent App\n",
        "fn elapsed(at: option<moment>, now: moment): duration = (match at { case some(at) => at, case none => now }) - now\ncomponent App\n",
        "fn elapsed(at: option<moment>, now: moment): option<duration> = some((match at { case some(at) => at, case none => now }) - now)\ncomponent App\n",
        "fn later(at: moment, by: duration): moment = (true ? at : at) + (true ? by : by)\ncomponent App\n",
        "fn scaled(by: duration, n: number): duration = (true ? by : by) * (true ? n : n)\ncomponent App\n",
        "fn negated(by: duration): duration = -(true ? by : by)\ncomponent App\n",
        "fn sooner(at: moment, now: moment): boolean = (true ? at : at) < now\ncomponent App\n",
        "fn same(at: moment, now: moment): boolean = (true ? at : at) == now\ncomponent App\n",
        "fn ages(at: moment, now: moment): duration[] = [(true ? at : at) - now]\ncomponent App\n",
        "fn gap(at: moment, now: moment, flag: boolean): duration = flag ? (flag ? at : now) - now : now - at\ncomponent App\n",
    ];
    let refused: Vec<String> = programs
        .iter()
        .filter_map(|text| compile(text).err().map(|refused| format!("{text}  =>  {:?}", refused.refusals.iter().map(|r| &r.message).collect::<Vec<_>>())))
        .collect();
    assert!(refused.is_empty(), "refused:\n{}", refused.join("\n"));
}

/// `none` beside a value that is never `none` is still refused, by the
/// rule of `==` and `!=`: a hint does not refuse it, the comparison does.
#[test]
fn none_compared_with_a_value_that_is_never_none_is_refused() {
    for text in [
        "fn f(n: number): boolean = n == none\ncomponent App\n",
        "fn f(n: number): boolean = none != n\ncomponent App\n",
        "fn f(n: number, flag: boolean): boolean = n == (flag ? none : none)\ncomponent App\n",
    ] {
        let refused = compile(text).expect_err(text);
        assert!(refused.refusals.iter().any(|refusal| refusal.id == "type.mismatch" && refusal.written == Some(Written::CompareNever)), "{text}: {:?}", refused.refusals);
    }
    compile("fn f(n: option<number>): boolean = n == none\ncomponent App\n").expect("an optional compared with none");
}
