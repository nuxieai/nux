//! Names given by name, at every place they are given, for every mix of
//! small sizes: one to three names declared, and up to three given, each
//! one of the names declared, a word near one declared name alone, or a
//! word near none (`zzzzzz`, `qqqqqq`, and `q`, too short to judge), in
//! either order. The rule they are held to:
//!
//! - A word near one declared name alone is refused where it is written,
//!   with the edit that renames it, and the name it was meant to be is not
//!   needed again.
//! - Every word near no declared name is one refusal, at the first of
//!   them, with each other such word as another place, never refused
//!   again. When the target still needs names, that refusal says them and
//!   has the target's declaration as another place too.
//! - When no word is near none and the target still needs names, one
//!   refusal is raised for them all, with the remedy of its place for one
//!   name still needed or for several.
//!
//! Each edit, put in place alone, reads and removes its refusal. The
//! compiler is the oracle; no test reads a message's words.

mod support;

use std::io::Write;

use primer_compile::refusals::{Refusal, Refused, Written};
use primer_compile::{Header, compile_with_tests};

/// Whether `refusal` gives the remedy of a place for one name still
/// needed (`true`) or for several (`false`), where its place tells them
/// apart.
fn needs_one(refusal: &Refusal) -> Option<bool> {
    match refusal.written? {
        Written::NeedsOne | Written::ShapeNeedsOne | Written::RowNeedsOne => Some(true),
        Written::NeedsMany | Written::ShapeNeedsMany | Written::RowNeedsMany => Some(false),
        _ => None,
    }
}

const HEADER: Header<'static> = Header { app: "app", experience: "by-name", version: 1 };

/// A program written for a place: the root's file, and for a place in a
/// test, the test file beside it, where the names are given.
struct Program {
    main: String,
    tests: Option<String>,
}

impl Program {
    /// The file the names are given in.
    fn text(&self) -> &str {
        self.tests.as_deref().unwrap_or(&self.main)
    }

    /// The text of the file `file` names, by its path without `.pr`.
    fn file(&self, file: &str) -> &str {
        if file == "main.test" { self.tests.as_deref().unwrap_or_default() } else { &self.main }
    }

    /// The program with `text` in place of the file `file` names.
    fn with(&self, file: &str, text: String) -> Self {
        if file == "main.test" { Self { main: self.main.clone(), tests: Some(text) } } else { Self { main: text, tests: self.tests.clone() } }
    }
}

fn compile(program: &Program) -> Result<(), Refused> {
    let mut files = vec![("main.pr", program.main.as_str())];
    if let Some(tests) = &program.tests {
        files.push(("main.test.pr", tests.as_str()));
    }
    compile_with_tests(&files, "main", &HEADER).map(|_| ())
}

/// What `place` writes for `declared`, given `args`.
fn written(place: &Place, declared: &[&str], args: &str) -> Program {
    Program { main: (place.build)(declared, args), tests: place.tests.map(|tests| tests(args)) }
}

const DECLARED: [&str; 3] = ["alpha", "bravo", "delta"];
const NEAR: [&str; 3] = ["alphq", "bravq", "deltq"];
const FAR: [&str; 3] = ["zzzzzz", "qqqqqq", "q"];

/// One place names are given by.
struct Place {
    what: &'static str,
    /// Whether the names it declares must each be given.
    needs: bool,
    /// What a given name is handed, and what stands between two.
    value: &'static str,
    between: &'static str,
    /// The root's file, from the names declared and those given.
    build: fn(&[&str], &str) -> String,
    /// For a place in a test, the test file, from the names given.
    tests: Option<fn(&str) -> String>,
}

fn typed(declared: &[&str], ty: &str) -> String {
    declared.iter().map(|name| format!("{name}: {ty}")).collect::<Vec<_>>().join(", ")
}

/// The root's way in: `opened`, declared at the top of the file as
/// [`OPENED`] says, runs `begin`.
const OPENED: &str = "event client opened()\n\n";
const ON: &str = "  on opened\n    begin\n";

const PLACES: &[Place] = &[
    Place {
        what: "a route row",
        needs: true,
        value: "1",
        between: ", ",
        build: |declared, args| {
            let props: String = declared.iter().map(|name| format!("    {name}: number\n")).collect();
            let given = if args.is_empty() { String::new() } else { format!("({args})") };
            format!("routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card{given}\n\ncomponent Card\n  props\n{props}")
        },
        tests: None,
    },
    Place {
        what: "a shape written out",
        needs: true,
        value: "1",
        between: ", ",
        build: |declared, args| {
            let fields: String = declared.iter().map(|name| format!("  {name}: number\n")).collect();
            format!("shape Pair\n{fields}\ncomponent App\n  derive pair = Pair({args})\n")
        },
        tests: None,
    },
    Place {
        what: "a function call",
        needs: true,
        value: "1",
        between: ", ",
        build: |declared, args| format!("fn sum({}): number = 1\n\ncomponent App\n  derive total = sum({args})\n", typed(declared, "number")),
        tests: None,
    },
    Place {
        what: "a send",
        needs: true,
        value: "1",
        between: ", ",
        build: |declared, args| format!("{OPENED}send note({})  needs server\n\ncomponent App\n{ON}  action begin\n    note({args})\n    exit\n", typed(declared, "number")),
        tests: None,
    },
    Place {
        what: "a send into a mutation",
        needs: true,
        value: "1",
        between: ", ",
        build: |declared, args| {
            format!(
                "{OPENED}shape Got\n  ok: boolean\nsend ask({}): Got  needs client\n\ncomponent App\n  mutation got: Got\n{ON}  action begin\n    send got = ask({args})\n",
                typed(declared, "number")
            )
        },
        tests: None,
    },
    Place {
        what: "a test's answer",
        needs: true,
        value: "1",
        between: " ",
        build: |declared, _| {
            let fields: String = declared.iter().map(|name| format!("  {name}: number\n")).collect();
            format!("{OPENED}shape Pair\n{fields}send ask(): Pair  needs client\n\ncomponent App\n  mutation got: Pair\n{ON}  action begin\n    send got = ask()\n")
        },
        tests: Some(|args| {
            let given = if args.is_empty() { String::new() } else { format!(" {args}") };
            format!("test \"it answers\"\n  event opened\n  ask answers{given}\n  expect ended\n")
        }),
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    Declared(usize),
    Near(usize),
    Far(usize),
}

impl Word {
    fn text(self) -> &'static str {
        match self {
            Word::Declared(index) => DECLARED[index],
            Word::Near(index) => NEAR[index],
            Word::Far(index) => FAR[index],
        }
    }
}

/// Every set of up to three words for `count` names declared, with no
/// name both given and given near, in the order listed and reversed.
fn givens(count: usize) -> Vec<Vec<Word>> {
    let mut options: Vec<Word> = (0..count).map(Word::Declared).collect();
    options.extend((0..count).map(Word::Near));
    options.extend((0..3).map(Word::Far));
    let mut out = Vec::new();
    let n = options.len();
    for mask in 0u32..(1 << n) {
        if mask.count_ones() > 3 {
            continue;
        }
        let chosen: Vec<Word> = (0..n).filter(|bit| mask & (1 << bit) != 0).map(|bit| options[bit]).collect();
        let clash = chosen.iter().any(|word| matches!(word, Word::Near(index) if chosen.contains(&Word::Declared(*index))));
        if clash {
            continue;
        }
        let mut reversed = chosen.clone();
        reversed.reverse();
        if reversed != chosen {
            out.push(reversed);
        }
        out.push(chosen);
    }
    out
}

/// Where `word=` is written on `line` (1-based column), as a name.
fn column_of(line: &str, word: &str) -> Option<u32> {
    let needle = format!("{word}=");
    let mut from = 0;
    while let Some(found) = line[from..].find(&needle) {
        let at = from + found;
        if line[..at].chars().last().is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
            return Some(line[..at].chars().count() as u32 + 1);
        }
        from = at + needle.len();
    }
    None
}

/// The ids a place refuses a word near none and a name still needed
/// with, learned from a program with that one mistake.
fn ids(place: &Place) -> (&'static str, Option<&'static str>) {
    let between = place.between;
    let one = |program: Program| -> Vec<&'static str> { compile(&program).err().map(|refused| refused.refusals.iter().map(|refusal| refusal.id).collect()).unwrap_or_default() };
    let unknown = if place.needs {
        one(written(place, &["alpha"], &format!("alpha={v}{between}zzzzzz={v}", v = place.value)))
    } else {
        one(written(place, &["alpha"], &format!("zzzzzz={}", place.value)))
    };
    let missing = if place.needs { one(written(place, &["alpha", "bravo"], &format!("alpha={}", place.value))) } else { Vec::new() };
    assert_eq!(unknown.len(), 1, "{}: one word near none is one refusal: {unknown:?}", place.what);
    let unknown = unknown[0];
    let missing = if place.needs {
        assert!(!missing.is_empty() && missing.iter().all(|id| *id == missing[0]), "{}: one name left out: {missing:?}", place.what);
        Some(missing[0])
    } else {
        None
    };
    (unknown, missing)
}

/// What is wrong with `refusal`'s edit, if anything, put in place in the
/// file the refusal is in.
fn judged(program: &Program, refusal: &Refusal) -> Option<String> {
    let edit = refusal.write.as_ref()?;
    let text = program.file(&refusal.file);
    if let Err(problem) = support::edit_reads(text, edit) {
        return Some(problem);
    }
    let edited = program.with(&refusal.file, support::with_edit(text, edit));
    let Err(again) = compile(&edited) else { return None };
    let start = support::moved(refusal.at.start, edit);
    let same = again.refusals.iter().find(|other| other.id == refusal.id && other.file == refusal.file && other.at.start == start)?;
    Some(format!("leaves its refusal: {same:#?}"))
}

#[test]
fn names_given_by_name_are_refused_by_one_rule() {
    let mut failures: Vec<String> = Vec::new();
    let mut programs = 0usize;
    for place in PLACES {
        let (unknown_id, missing_id) = ids(place);
        for count in 1..=3 {
            let declared = &DECLARED[..count];
            for given in givens(count) {
                let args: Vec<String> = given.iter().map(|word| format!("{}={}", word.text(), place.value)).collect();
                let program = written(place, declared, &args.join(place.between));
                let text = program.text();
                programs += 1;
                let refusals = match compile(&program) {
                    Ok(()) => Vec::new(),
                    Err(refused) => refused.refusals,
                };
                let case = format!("{} declaring {declared:?}, given {:?}", place.what, given.iter().map(|word| word.text()).collect::<Vec<_>>());
                // Where each word is written.
                // The last line that holds them.
                let lines: Vec<&str> = text.lines().collect();
                let line_of_args = lines.iter().rposition(|line| !args.is_empty() && line.contains(args[0].as_str()));
                let at = |word: Word| -> Option<(u32, u32)> {
                    let line = line_of_args?;
                    Some((line as u32 + 1, column_of(text.lines().nth(line)?, word.text())?))
                };
                let at_word = |word: Word| -> Vec<&Refusal> {
                    let Some((line, column)) = at(word) else { return Vec::new() };
                    refusals.iter().filter(|refusal| refusal.at.start.line == line && refusal.at.start.column == column).collect()
                };
                let declared_given = |index: usize| given.contains(&Word::Declared(index));
                // The words paired with a declared name, and the rest that
                // are not declared, in the order written.
                let paired: Vec<Word> = given.iter().copied().filter(|word| matches!(word, Word::Near(_))).collect();
                let unpaired: Vec<Word> = given.iter().copied().filter(|word| matches!(word, Word::Far(_))).collect();
                let missing: Vec<usize> = if place.needs {
                    (0..count).filter(|&index| !declared_given(index) && !paired.contains(&Word::Near(index))).collect()
                } else {
                    Vec::new()
                };
                let mut wanted = 0usize;
                for &word in &given {
                    let here = at_word(word);
                    if matches!(word, Word::Declared(_)) && !here.is_empty() {
                        failures.push(format!("{case}: a name declared is refused: {here:#?}\n{text}"));
                    }
                }
                for &word in &paired {
                    wanted += 1;
                    let here = at_word(word);
                    if here.len() != 1 || here[0].id != unknown_id || here[0].write.is_none() {
                        failures.push(format!("{case}: one `{unknown_id}` with an edit at `{}`: {refusals:#?}\n{text}", word.text()));
                    }
                }
                // Every word not paired is one refusal, at the first, with
                // the others as its other places; when names are still
                // needed, it says them, and the declaration is another
                // place of it too.
                if let Some((&first_word, others)) = unpaired.split_first() {
                    wanted += 1;
                    let first = at_word(first_word);
                    if first.len() != 1 || first[0].id != unknown_id {
                        failures.push(format!("{case}: one `{unknown_id}` at `{}`: {refusals:#?}\n{text}", first_word.text()));
                    } else {
                        let also: Vec<(u32, u32)> = first[0].also.iter().map(|also| (also.at.start.line, also.at.start.column)).collect();
                        for &other in others {
                            if !at_word(other).is_empty() || at(other).is_none_or(|place| !also.contains(&place)) {
                                failures.push(format!("{case}: `{}` is another place of the one refusal: {refusals:#?}\n{text}", other.text()));
                            }
                        }
                        if !missing.is_empty() && also.len() < unpaired.len() {
                            failures.push(format!("{case}: the one refusal names the target as another place: {:#?}", first[0]));
                        }
                    }
                } else if !missing.is_empty() {
                    // Names still needed, and no word to blame: one
                    // refusal that names them all.
                    wanted += 1;
                    // Not one at a word given: a place may refuse a word
                    // with the id it refuses a name still needed with.
                    let at_a_word = |refusal: &Refusal| given.iter().any(|&word| at(word) == Some((refusal.at.start.line, refusal.at.start.column)));
                    let needed: Vec<&Refusal> = refusals.iter().filter(|refusal| Some(refusal.id) == missing_id && !at_a_word(refusal)).collect();
                    let names: Vec<&str> = missing.iter().map(|&index| DECLARED[index]).collect();
                    if needed.len() != 1 || needs_one(needed[0]).is_some_and(|one| one != (names.len() == 1)) {
                        failures.push(format!("{case}: one refusal names {names:?} as still needed: {refusals:#?}\n{text}"));
                    }
                }
                if refusals.len() != wanted {
                    failures.push(format!("{case}: {wanted} refusals, found {}: {refusals:#?}\n{text}", refusals.len()));
                }
                for refusal in &refusals {
                    if let Some(problem) = judged(&program, refusal) {
                        failures.push(format!("{case}: the edit of {refusal:#?} {problem}"));
                    }
                }
            }
        }
    }
    // How many fail, by place and what is wrong.
    let mut tally: Vec<(String, usize)> = Vec::new();
    for failure in &failures {
        let place = failure.split(" declaring").next().unwrap_or_default();
        let what = failure.split_once("]: ").map(|(_, rest)| rest).unwrap_or_default();
        // The words of the problem, each quoted name as `_` and each count
        // as `n`.
        let what: String = what.split(':').next().unwrap_or_default().split('`').enumerate().map(|(index, part)| if index % 2 == 1 { "_" } else { part }).collect();
        let what: String = what.split_whitespace().map(|word| if word.chars().all(|c| c.is_ascii_digit()) { "n" } else { word }).collect::<Vec<_>>().join(" ");
        let key = format!("{place}: {what}");
        match tally.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, count)) => *count += 1,
            None => tally.push((key, 1)),
        }
    }
    let tally: Vec<String> = tally.iter().map(|(key, count)| format!("{count} {key}")).collect();
    let _ = writeln!(std::io::stderr(), "programs: {programs}, failures: {}\n{}", failures.len(), tally.join("\n"));
    let mut seen: Vec<&str> = Vec::new();
    let mut shown: Vec<&str> = Vec::new();
    for failure in &failures {
        let what = failure.split_once("]: ").map_or("", |(_, rest)| rest).split(['`', ':']).next().unwrap_or_default();
        if !seen.contains(&what) {
            seen.push(what);
            shown.push(failure);
        }
    }
    assert!(failures.is_empty(), "{programs} programs, {} failures:\n{}\n\n{}", failures.len(), tally.join("\n"), shown.join("\n\n"));
}
