//! Every edit the checker offers for a value, in every context an
//! expression is written in. Each value the edits of this crate are made
//! for (a number where text is wanted, a value that is not a boolean
//! where a condition is asked, a value handed by name where values are
//! handed in order) is written inside every form the grammar has, up to
//! two deep, and a `match` around them: bare, in brackets, as an argument
//! and a named one, in a template's part, in a list, as a shape's field,
//! in a branch of an `if` and a case of a `match`, after `not` and `-`,
//! as the `case none` of a `match` on an option, and on either side of
//! `==`, `and`, `or` and `+`. A value with
//! `=>` is read only in a view, never as one of these values, so it is no
//! context here.
//!
//! Wherever an edit is offered, it is put in place alone: the reader
//! refuses nothing on the lines it writes that it did not refuse there
//! before ([`support::edit_reads`]), and the refusal it is the edit of is
//! gone. The compiler is the oracle; no test reads a message's words.

mod support;

use std::io::Write;

use primer_compile::refusals::{Refusal, Refused};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "edits", version: 1 };

fn compile(files: &[(&str, &str)]) -> Result<(), Refused> {
    compile_with_tests(files, "main", &HEADER).map(|_| ())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Paren,
    Argument,
    Named,
    /// A template's part: `${f(x)}`, the value an argument inside it.
    Template,
    List,
    Shape,
    If,
    /// `x ? … : …`: the value asked as a condition.
    Condition,
    Not,
    AndLeft,
    OrRight,
    OtherwiseRight,
    CompareLeft,
    CompareRight,
    AddLeft,
    AddRight,
    Negative,
}

const FORMS: [Form; 17] = [
    Form::Paren,
    Form::Argument,
    Form::Named,
    Form::Template,
    Form::List,
    Form::Shape,
    Form::If,
    Form::Condition,
    Form::Not,
    Form::AndLeft,
    Form::OrRight,
    Form::OtherwiseRight,
    Form::CompareLeft,
    Form::CompareRight,
    Form::AddLeft,
    Form::AddRight,
    Form::Negative,
];

/// What a program is built from: declarations at the top of its file, and
/// names of a type read where the value is written.
#[derive(Default)]
struct Built {
    top: Vec<String>,
    names: Vec<(String, String)>,
}

impl Built {
    /// A name of type `ty`, which may be `none`.
    fn optional(&mut self, ty: &str) -> String {
        let name = format!("p{}", self.names.len());
        let ty = support::optional_type(ty);
        self.names.push((name.clone(), ty));
        name
    }
}

/// `form` around `inner`, written where a `ty` is wanted: what it is
/// written and the type the place around it wants.
fn wrap(form: Form, inner: &str, ty: &str, built: &mut Built) -> (String, String) {
    let n = built.top.len();
    match form {
        Form::Paren => (format!("({inner})"), ty.to_string()),
        Form::Argument => {
            built.top.push(format!("fn f{n}(x: {ty}): boolean = true\n"));
            (format!("f{n}({inner})"), "boolean".to_string())
        }
        Form::Named => {
            built.top.push(format!("fn f{n}(x: {ty}): boolean = true\n"));
            (format!("f{n}(x={inner})"), "boolean".to_string())
        }
        Form::Template => {
            built.top.push(format!("fn f{n}(x: {ty}): string = \"a\"\n"));
            (format!("`${{f{n}({inner})}}`"), "string".to_string())
        }
        Form::List => (format!("[{inner}]"), format!("{ty}[]")),
        Form::Shape => {
            built.top.push(format!("shape W{n}\n  v: {ty}\n"));
            (format!("W{n}(v={inner})"), format!("W{n}"))
        }
        Form::If => (format!("flag ? {inner} : {inner}"), ty.to_string()),
        Form::Condition => (format!("({inner}) ? 1 : 2"), "number".to_string()),
        Form::Not => (format!("not {inner}"), "boolean".to_string()),
        Form::AndLeft => (format!("{inner} and flag"), "boolean".to_string()),
        Form::OrRight => (format!("flag or {inner}"), "boolean".to_string()),
        Form::OtherwiseRight => {
            let other = built.optional(ty);
            let held = if support::is_option(ty) { "some(v)" } else { "v" };
            (format!("match {other} {{ case some(v) => {held}, case none => {inner} }}"), ty.to_string())
        }
        // Compared with a name that may be `none`, so a value that is
        // never `none` is held in `some(…)` first.
        Form::CompareLeft => {
            let other = built.optional(ty);
            (format!("{} == {other}", held_some(inner, ty)), "boolean".to_string())
        }
        Form::CompareRight => {
            let other = built.optional(ty);
            (format!("{other} == {}", held_some(inner, ty)), "boolean".to_string())
        }
        Form::AddLeft => (format!("{inner} + 1"), "number".to_string()),
        Form::AddRight => (format!("1 + {inner}"), "number".to_string()),
        Form::Negative => (format!("-{inner}"), "number".to_string()),
    }
}

/// `inner`, of type `ty`, as an option: in `some(…)` unless it is one.
fn held_some(inner: &str, ty: &str) -> String {
    if support::is_option(ty) { inner.to_string() } else { format!("some({inner})") }
}

/// A value an edit is offered for: written as `core`, where the place
/// right around it wants a `ty`, and whether it is handed by name to an
/// action that takes its values in order.
#[derive(Debug, Clone, Copy)]
struct Seed {
    what: &'static str,
    core: &'static str,
    ty: &'static str,
    by_name: bool,
}

const SEEDS: &[Seed] = &[
    Seed { what: "a number where text is wanted", core: "count", ty: "string", by_name: false },
    Seed { what: "a number asked as a condition", core: "count", ty: "number", by_name: false },
    Seed { what: "text asked as a condition", core: "note", ty: "string", by_name: false },
    Seed { what: "an optional asked as a condition", core: "maybe", ty: "option<number>", by_name: false },
    Seed { what: "a value handed by name to an action", core: "1", ty: "number", by_name: true },
];

/// The program `forms` (innermost first) make around `seed`, and whether
/// a `match` is around them all.
fn program(seed: &Seed, forms: &[Form], matched: bool) -> String {
    let mut built = Built::default();
    let (mut expr, mut ty) = (seed.core.to_string(), seed.ty.to_string());
    for &form in forms {
        (expr, ty) = wrap(form, &expr, &ty, &mut built);
    }
    let top = built.top.concat();
    if seed.by_name {
        let states: String = built.names.iter().map(|(name, ty)| format!("  state {name}: {ty} = none\n")).collect();
        return format!(
            "{top}event client opened()\n\ncomponent App\n  state flag = false\n{states}  on opened\n    begin\n  action begin\n    set(v={expr})\n  action set(v: {ty})\n    exit\n"
        );
    }
    let body = if matched { format!("\n  match (flag ? some(1) : none) {{ case none => {expr}, case some(n) => {expr} }}\n") } else { format!(" {expr}\n") };
    let mut parameters = vec!["count: number".to_string(), "note: string".to_string(), "maybe: option<number>".to_string(), "flag: boolean".to_string()];
    parameters.extend(built.names.iter().map(|(name, ty)| format!("{name}: {ty}")));
    format!("{top}fn probe({}): {ty} ={body}component App\n", parameters.join(", "))
}

/// Every sequence of forms up to two deep, innermost first.
fn sequences() -> Vec<Vec<Form>> {
    let mut out = vec![Vec::new()];
    for &one in &FORMS {
        out.push(vec![one]);
        for &two in &FORMS {
            out.push(vec![one, two]);
        }
    }
    out
}

/// What is wrong with `refusal`'s edit in `text`, if anything: the reader
/// refuses what it writes, or the refusal is still there once it is put
/// in place.
fn judged(text: &str, refusal: &Refusal) -> Option<String> {
    let edit = refusal.write.as_ref()?;
    if let Err(problem) = support::edit_reads(text, edit) {
        return Some(problem);
    }
    let edited = support::with_edit(text, edit);
    let Err(again) = compile(&[("main.pr", edited.as_str())]) else { return None };
    let start = support::moved(refusal.at.start, edit);
    // The same refusal: a refusal of a wider value that starts where it
    // did is another one.
    let same = again.refusals.iter().find(|other| other.id == refusal.id && other.file == refusal.file && other.at.start == start && other.written == refusal.written)?;
    Some(format!("leaves its refusal: {same:#?}"))
}

#[test]
fn every_edit_reads_in_every_context() {
    let mut failures: Vec<String> = Vec::new();
    let mut offered = 0usize;
    let mut programs = 0usize;
    for seed in SEEDS {
        for forms in sequences() {
            for matched in [false, true] {
                if matched && seed.by_name {
                    continue;
                }
                let text = program(seed, &forms, matched);
                programs += 1;
                let Err(refused) = compile(&[("main.pr", text.as_str())]) else { continue };
                for refusal in refused.refusals.iter().filter(|refusal| refusal.write.is_some()) {
                    offered += 1;
                    if let Some(problem) = judged(&text, refusal) {
                        failures.push(format!("{} in {forms:?}{}: `{}` {}: {problem}", seed.what, if matched { " in a match" } else { "" }, refusal.id, refusal.message));
                    }
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "programs: {programs}, edits offered: {offered}, edits that do not hold: {}", failures.len());
    // How many fail, by the value and the first form around it, and what
    // is wrong.
    let mut tally: Vec<(String, usize)> = Vec::new();
    for failure in &failures {
        let what = failure.split(" in [").next().unwrap_or_default();
        let form = failure.split(" in [").nth(1).and_then(|rest| rest.split([',', ']']).next()).unwrap_or_default();
        let problem = if failure.contains("leaves a line the reader refuses") { "the reader refuses it" } else { "its refusal stays" };
        let key = format!("{what}, innermost {form}: {problem}");
        match tally.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, count)) => *count += 1,
            None => tally.push((key, 1)),
        }
    }
    let tally: Vec<String> = tally.iter().map(|(key, count)| format!("{count} {key}")).collect();
    // The first failure of each problem with each value.
    let mut seen: Vec<String> = Vec::new();
    let mut shown: Vec<&str> = Vec::new();
    for failure in &failures {
        let what = failure.split(" in [").next().unwrap_or_default();
        let key = format!("{what} {}", failure.contains("leaves a line the reader refuses"));
        if !seen.contains(&key) {
            seen.push(key);
            shown.push(failure);
        }
    }
    assert!(failures.is_empty(), "{} edits do not hold:\n{}\n\n{}", failures.len(), tally.join("\n"), shown.join("\n\n"));
}
