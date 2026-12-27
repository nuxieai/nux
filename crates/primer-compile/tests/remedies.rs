//! Each kind raised at many places that differ in what the author should
//! write there ([`refusals::AT_EACH_PLACE`]) gives, at each place, an edit
//! or a remedy of its own, never the kind's general remedy alone. Every
//! edit, applied alone, removes its refusal; every `also` is another
//! place, in a file of the program, at a name. A name given under a name
//! the target does not declare, beside names the target still needs, is
//! one refusal.
//!
//! The compiler is the oracle: no test here reads a message's words. The
//! inventory reaches each kind's wrong program, the mistake corpus, the
//! places of `suggestion_sets.rs` (held there, where its place list is)
//! and the programs written here. It cannot reach a place no program of
//! those raises: a place is held only once some program makes it raise.

mod support;

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use primer_compile::refusals::{self, AT_EACH_PLACE, File, Refusal, Refused};
use primer_compile::{Asset, Drawing, Header, compile_with_tests, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "remedies", version: 1 };

fn compile(files: &[(&str, &str)]) -> Result<(), Refused> {
    compile_with_tests(files, "main", &HEADER).map(|_| ())
}

fn crate_dir() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// A program: what it is called, its files, its root, and the folder's
/// other files handed in beside them.
struct Program {
    name: String,
    files: Vec<(String, String)>,
    root: String,
    assets: &'static [Asset<'static>],
    drawings: &'static [Drawing<'static>],
}

impl Program {
    fn handed(&self) -> Vec<(&str, &str)> {
        self.files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect()
    }

    fn refused(&self) -> Option<Refused> {
        compile_with_tests_in(&self.handed(), self.assets, self.drawings, &self.root, &HEADER).err()
    }

    fn text_of(&self, file: &str) -> Option<&str> {
        self.files.iter().find(|(path, _)| path.strip_suffix(".pr").unwrap_or(path) == file).map(|(_, text)| text.as_str())
    }
}

/// Every kind's wrong program, but those padded past a limit of a whole
/// file, which raise no kind of [`AT_EACH_PLACE`].
fn wrong_programs() -> Vec<Program> {
    refusals::kinds()
        .filter(|kind| kind.wrong.padding == 0)
        .map(|kind| Program {
            name: format!("the wrong program of {}", kind.id),
            files: kind.wrong.files.iter().map(|File { path, text }| (path.to_string(), text.to_string())).collect(),
            root: kind.wrong.root.to_string(),
            assets: kind.wrong.assets,
            drawings: kind.wrong.drawings,
        })
        .collect()
}

/// Each case of the mistake corpus: Stillwater with the case's file in
/// place of its own, or added beside its files where it has none of that
/// path; a case of two files (`main+main.test`) has each. Each is checked
/// beside the corpus's other files ([`support::corpus_assets`]).
fn corpus() -> Vec<Program> {
    let assets = support::corpus_assets();
    let names = ["main", "paywall", "plan-card", "screens", "done", "main.test"];
    let stillwater: Vec<(String, String)> =
        names.iter().map(|file| (format!("{file}.pr"), read(crate_dir().join(format!("fixtures/stillwater/{file}.pr"))))).collect();
    let cases_dir = crate_dir().join("fixtures/mistakes/cases");
    let mut dirs: Vec<String> = fs::read_dir(&cases_dir)
        .unwrap_or_else(|error| panic!("{}: {error}", cases_dir.display()))
        .filter_map(|entry| {
            let entry = entry.expect("a case entry");
            if !entry.file_type().expect("an entry type").is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().expect("a UTF-8 folder name");
            (!name.contains('.')).then_some(name)
        })
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|dir_name| {
            let folder = cases_dir.join(&dir_name);
            let row = read(folder.join("case.tsv"))
                .lines()
                .find(|line| !line.starts_with('#') && !line.trim().is_empty())
                .unwrap_or_else(|| panic!("{dir_name}: missing row in case.tsv"))
                .to_string();
            let cells: Vec<&str> = row.split('\t').collect();
            let (number, slug) = (cells[0], cells[1]);
            let mut files = stillwater.clone();
            for file in cells[2].split('+') {
                let own = format!("{file}.pr");
                let wrong = read(folder.join(&own));
                match files.iter_mut().find(|(path, _)| *path == own) {
                    Some((_, text)) => *text = wrong,
                    None => files.push((own, wrong)),
                }
            }
            Program { name: format!("case {number}-{slug}"), files, root: "main".to_string(), assets, drawings: &[] }
        })
        .collect()
}

fn main_only(name: impl Into<String>, text: impl Into<String>) -> Program {
    Program { name: name.into(), files: vec![("main.pr".to_string(), text.into())], root: "main".to_string(), assets: &[], drawings: &[] }
}

/// Whether `refusal` is of a kind of [`AT_EACH_PLACE`] and carries the
/// kind's general remedy with no edit.
fn general_alone(refusal: &Refusal) -> bool {
    let at_each = refusals::kind_of(refusal.id).is_some_and(|kind| AT_EACH_PLACE.contains(&kind));
    at_each && refusal.general() && refusal.write.is_none()
}

/// What the refusals of the kinds of [`AT_EACH_PLACE`] carry, by kind:
/// a remedy of their own, an edit with the general remedy, the general
/// remedy alone.
#[derive(Default, Clone, Copy)]
struct Carried {
    own: usize,
    edit: usize,
    general: usize,
}

fn tally(counts: &mut Vec<(&'static str, Carried)>, refusal: &Refusal) {
    let Some(kind) = refusals::kind_of(refusal.id).filter(|kind| AT_EACH_PLACE.contains(kind)) else { return };
    let index = match counts.iter().position(|(id, _)| *id == kind.id) {
        Some(index) => index,
        None => {
            counts.push((kind.id, Carried::default()));
            counts.len() - 1
        }
    };
    let carried = &mut counts[index].1;
    if !refusal.general() {
        carried.own += 1;
    } else if refusal.write.is_some() {
        carried.edit += 1;
    } else {
        carried.general += 1;
    }
}

/// Part one: no refusal of a kind raised at many places carries the
/// kind's general remedy alone, in any program the inventory reaches.
#[test]
fn no_place_of_a_kind_raised_at_many_gives_its_general_remedy_alone() {
    let mut failures = Vec::new();
    let mut counts: Vec<(&'static str, Carried)> = Vec::new();
    let mut programs = wrong_programs();
    programs.extend(corpus());
    programs.extend(edited_programs());
    programs.extend(by_name_programs().into_iter().map(|(program, _)| program));
    for program in &programs {
        let Some(refused) = program.refused() else { continue };
        for refusal in &refused.refusals {
            tally(&mut counts, refusal);
            if general_alone(refusal) {
                failures.push(format!("{}: {refusal:#?}", program.name));
            }
        }
    }
    counts.sort_by_key(|(id, _)| *id);
    for (id, carried) in &counts {
        let _ = writeln!(std::io::stderr(), "{id}: {} own, {} edit, {} general alone", carried.own, carried.edit, carried.general);
    }
    assert!(failures.is_empty(), "{} refusals give the general remedy alone:\n{}", failures.len(), failures.join("\n"));
}

/// Whether `text` is a name as the language writes one: a word, or a
/// font's name or its file, which are written in quotes.
fn is_name(text: &str) -> bool {
    if let Some(quoted) = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
        return !quoted.is_empty() && !quoted.contains('"');
    }
    let mut chars = text.chars();
    // A tag a library declares is named with hyphens, `text-range`.
    chars.next().is_some_and(|first| first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// The text `at` covers in `text`, on one line.
fn covered(text: &str, at: primer_compile::syntax::Span) -> Option<String> {
    if at.start.line != at.end.line {
        return None;
    }
    let line = text.lines().nth((at.start.line as usize).checked_sub(1)?)?;
    let start = (at.start.column as usize).checked_sub(1)?;
    let end = (at.end.column as usize).checked_sub(1)?;
    Some(line.chars().skip(start).take(end.saturating_sub(start)).collect())
}

/// Every `also`: in a file of the program or a library it ships, at a
/// name written there, and never the refusal's own place.
#[test]
fn every_also_is_another_place_at_a_name() {
    let mut failures = Vec::new();
    let mut seen = 0usize;
    let mut programs = wrong_programs();
    programs.extend(corpus());
    programs.extend(edited_programs());
    programs.extend(by_name_programs().into_iter().map(|(program, _)| program));
    for program in &programs {
        let Some(refused) = program.refused() else { continue };
        for refusal in &refused.refusals {
            for also in &refusal.also {
                seen += 1;
                if also.file == refusal.file && also.at == refusal.at {
                    failures.push(format!("{}: an `also` at the refusal's own place: {refusal:#?}", program.name));
                    continue;
                }
                let Some(text) = program.text_of(&also.file).map(str::to_string).or_else(|| primer_compile::library(&also.file).map(str::to_string)) else {
                    failures.push(format!("{}: an `also` in a file the program does not hold: {refusal:#?}", program.name));
                    continue;
                };
                // A repeat of the same mistake is pointed to at its own
                // place, which is a refusal's place, not a name.
                if refusal.repeats > 0 && also.at.start.line != also.at.end.line {
                    continue;
                }
                match covered(&text, also.at) {
                    Some(name) if is_name(&name) || refusal.repeats > 0 => {}
                    other => failures.push(format!("{}: an `also` at {other:?}, not a name: {refusal:#?}", program.name)),
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "also places: {seen}");
    assert!(seen > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Programs where the edits this crate offers for a value of the wrong
/// type are offered: a condition handed a number, a text or an optional,
/// at each place a condition is written, and text expected where a
/// number is given, at each place that expects text.
const CONDITIONS: &str = "\
event client opened()

routes nav
  home \"/\"

component App
  state count = 1  persist
  state note = \"x\"  persist
  state maybe: option<number> = none  persist
  state flag = false  persist
  derive shown = <VALUE> ? 1 : 2
  derive negated = not <NOT>
  derive both = <AND> and flag
  derive either = flag or <OR>
  on opened
    begin
  action begin
    if <STEP>
      nav = push(nav, path(\"home\"))
    else
      exit
  task later  when <WHEN>
    after(next 18:00, stop)
  action stop
    exit
  view
    for e in stack(nav) key=e.id
      Card

component Card
  state shown = 1
  view
    if <VIEW>
      text \"shown\"
";

/// The value each condition place is given, by what it is: its marker
/// and the value of each type that is not a boolean.
const CONDITION_PLACES: &[&str] = &["<VALUE>", "<NOT>", "<AND>", "<OR>", "<STEP>", "<WHEN>", "<VIEW>"];

/// The values a condition may be handed in error, where each place reads
/// them.
fn condition_values(marker: &str) -> &'static [&'static str] {
    match marker {
        "<VIEW>" => &["shown"],
        _ => &["count", "note", "maybe"],
    }
}

/// Where text is expected and a number given: each marker, written with
/// `count` (or `x` where a function reads its parameter).
const TEXT: &str = "\
routes nav
  home \"/\"

event client opened()

shape Price
  amount: number
  label: string

fn label_of(t: string): string = t
fn quoted(x: number): string = <RETURN>
send report(reason: string)  needs server

component App
  state count = 1
  state note = \"x\"
  derive price = Price(amount=1, label=<FIELD>)
  derive labelled = label_of(<PARAMETER>)
  on opened
    begin
  action begin
    note = <STATE>
    report(reason=<SEND>)
    noted(<RECEIVES>)
    nav = push(nav, path(\"home\"))
  action noted(t: string)
    note = t
  action leave
    report(reason=<REASON>)
    nav = empty(nav)
  view
    for e in stack(nav) key=e.id
      Card(title=<PROP>)

component Card
  props
    title: string
  state count = 1
  state note = \"x\"
  action tap
    count = 2
  view
    column
      text <CONTENT>
      button press=tap label=<LABEL>
";

const TEXT_PLACES: &[&str] = &["<RETURN>", "<FIELD>", "<PARAMETER>", "<PROP>", "<STATE>", "<SEND>", "<RECEIVES>", "<REASON>", "<CONTENT>", "<LABEL>"];

/// A template with every marker but `marker` written right.
fn written_but(template: &str, places: &[&str], marker: &str, wrong: &str, right: &dyn Fn(&str) -> &'static str) -> String {
    let mut text = template.to_string();
    for place in places {
        let value = if *place == marker { wrong } else { right(place) };
        text = text.replace(place, value);
    }
    text
}

/// The programs [`edits_offered_remove_their_refusal`] runs.
fn edited_programs() -> Vec<Program> {
    let mut programs = Vec::new();
    for marker in CONDITION_PLACES {
        for value in condition_values(marker) {
            let right = |place: &str| match place {
                "<VIEW>" => "shown > 0",
                _ => "flag",
            };
            let text = written_but(CONDITIONS, CONDITION_PLACES, marker, value, &right);
            programs.push(main_only(format!("a condition {marker} handed `{value}`"), text));
        }
    }
    for marker in TEXT_PLACES {
        let wrong = if *marker == "<RETURN>" { "x" } else { "count" };
        let right = |place: &str| if place == "<RETURN>" { "\"x\"" } else { "note" };
        let text = written_but(TEXT, TEXT_PLACES, marker, wrong, &right);
        programs.push(main_only(format!("text expected at {marker}, given a number"), text));
    }
    programs
}

/// Part two: each edit offered at a place of a kind raised at many
/// places, applied alone, removes its refusal; each program here is
/// offered one at the place it was written wrong.
#[test]
fn edits_offered_remove_their_refusal() {
    let mut failures = Vec::new();
    let mut edits = 0usize;
    let compile_main = |files: &[(&str, &str)]| compile(files);
    for program in edited_programs() {
        let Some(refused) = program.refused() else {
            failures.push(format!("{} compiles", program.name));
            continue;
        };
        let offered: Vec<&Refusal> = refused
            .refusals
            .iter()
            .filter(|refusal| refusals::kind_of(refusal.id).is_some_and(|kind| AT_EACH_PLACE.contains(&kind)) && refusal.write.is_some())
            .collect();
        if offered.is_empty() {
            failures.push(format!("{}: no edit offered: {:#?}", program.name, refused.refusals));
        }
        let handed = program.handed();
        for refusal in offered {
            edits += 1;
            let Some((_, answer)) = support::run_edit(&handed, refusal, compile_main) else { continue };
            if let Err(again) = answer {
                let start = support::moved(refusal.at.start, refusal.write.as_ref().expect("an edit"));
                let there: Vec<&Refusal> = again.refusals.iter().filter(|other| other.file == refusal.file && other.at.start == start).collect();
                if !there.is_empty() {
                    failures.push(format!("{}: the edit of {refusal:#?} leaves {there:#?}", program.name));
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "edits applied: {edits}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// One place names are given by: a program with `<ARGS>` where the names
/// are given, the names it gives when it is right, the text that
/// declares the names (the first of it in the program), and whether the
/// place has names that must be given.
struct ByName {
    what: &'static str,
    text: &'static str,
    /// For a place in a test, the test file beside `text`, where the names
    /// are given; empty for every other place.
    tests: &'static str,
    right: &'static str,
    declares: &'static str,
    /// Whether the target declares names that must be given.
    needs: bool,
}

/// Every target declares the names `lamp` and `lamb`. `lams` is as near
/// to each, `lapm` near `lamp` alone, `zzzzzz` near neither, and `q` is
/// too short to judge.
const BY_NAME: &[ByName] = &[
    ByName {
        what: "a route row",
        text: "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(<ARGS>)\n\ncomponent Card\n  props\n    lamp: number\n    lamb: number\n",
        tests: "",
        right: "lamp=1, lamb=2",
        declares: "props",
        needs: true,
    },
    ByName {
        what: "a shape written out",
        text: "shape Pair\n  lamp: number\n  lamb: number\n\ncomponent App\n  derive pair = Pair(<ARGS>)\n",
        tests: "",
        right: "lamp=1, lamb=2",
        declares: "Pair",
        needs: true,
    },
    ByName {
        what: "a function call",
        text: "fn sum(lamp: number, lamb: number): number = lamp + lamb\n\ncomponent App\n  derive total = sum(<ARGS>)\n",
        tests: "",
        right: "lamp=1, lamb=2",
        declares: "sum",
        needs: true,
    },
    ByName {
        what: "a send",
        text: "event client opened()\n\nsend note(lamp: number, lamb: number)  needs server\n\ncomponent App\n  on opened\n    begin\n  action begin\n    note(<ARGS>)\n    exit\n",
        tests: "",
        right: "lamp=1, lamb=2",
        declares: "note",
        needs: true,
    },
    ByName {
        what: "a send into a mutation",
        text: "event client opened()\n\nshape Got\n  ok: boolean\nsend ask(lamp: number, lamb: number): Got  needs client\n\ncomponent App\n  mutation got: Got\n  on opened\n    begin\n  action begin\n    send got = ask(<ARGS>)\n",
        tests: "",
        right: "lamp=1, lamb=2",
        declares: "ask",
        needs: true,
    },
    ByName {
        what: "a test's answer",
        text: "event client opened()\n\nshape Pair\n  lamp: number\n  lamb: number\nsend ask(): Pair  needs client\n\ncomponent App\n  mutation got: Pair\n  on opened\n    begin\n  action begin\n    send got = ask()\n",
        tests: "test \"it answers\"\n  event opened\n  ask answers <ARGS>\n  expect ended\n",
        right: "lamp=1 lamb=2",
        declares: "Pair",
        needs: true,
    },
];

/// The four ways a word has no single near name.
const NO_SINGLE: &[(&str, &str)] = &[("no near name", "zzzzzz"), ("two near names", "lams"), ("too short", "q"), ("lookups spent", "lapm")];

/// The case, its program, and the word it gives in error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Given {
    /// The right names and one more, unknown.
    UnknownOnly,
    /// One right name, the other left out.
    MissingOnly,
    /// An unknown name in place of both.
    Both,
}

/// What `place` gives in `case` with the stray word `word`.
fn args(place: &ByName, case: Given, word: &str) -> String {
    let value = "1";
    let (equals, comma) = if place.what == "a test's answer" { ("=", " ") } else { ("=", ", ") };
    let stray = format!("{word}{equals}{value}");
    match (case, place.what) {
        (Given::UnknownOnly, _) => format!("{}{comma}{stray}", place.right),
        (Given::MissingOnly, _) => place.right.split(comma).next().unwrap_or_default().to_string(),
        (Given::Both, _) => stray,
    }
}

/// Unknown names read before the place, enough to spend the lookups.
fn spend_lookups(text: &str) -> String {
    let mut spent = String::new();
    for index in 0..primer_compile::limits::MAX_LOOKUPS {
        spent.push_str(&format!("  derive spent_{index} = qwerty_{index}\n"));
    }
    // Into the first component, after its line.
    let at = text.find("component App\n").expect("a component App") + "component App\n".len();
    let mut out = text.to_string();
    out.insert_str(at, &spent);
    out
}

/// Every by-name place, in each case and each way a word has no single
/// near name, and what it is.
fn by_name_programs() -> Vec<(Program, (usize, Given, usize))> {
    let mut programs = Vec::new();
    for (place_index, place) in BY_NAME.iter().enumerate() {
        for case in [Given::UnknownOnly, Given::MissingOnly, Given::Both] {
            // Where no name must be given, none is missing.
            if case == Given::MissingOnly && !place.needs {
                continue;
            }
            for (way_index, (way, word)) in NO_SINGLE.iter().enumerate() {
                let given = args(place, case, word);
                let text = place.text.replace("<ARGS>", &given);
                let text = if *way == "lookups spent" { spend_lookups(&text) } else { text };
                let mut program = main_only(format!("{} ({case:?}, {way})", place.what), text);
                if !place.tests.is_empty() {
                    program.files.push(("main.test.pr".to_string(), place.tests.replace("<ARGS>", &given)));
                }
                programs.push((program, (place_index, case, way_index)));
            }
        }
    }
    programs
}

/// The place of the first `word` given by name in the line holding the
/// place's arguments, as a line and a column.
fn stray_at(text: &str, word: &str, equals: &str) -> Option<(u32, u32)> {
    let needle = format!("{word}{equals}");
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("derive spent_") {
            continue;
        }
        let mut from = 0;
        while let Some(found) = line[from..].find(&needle) {
            let at = from + found;
            let before = line[..at].chars().last();
            if before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                return Some((index as u32 + 1, line[..at].chars().count() as u32 + 1));
            }
            from = at + needle.len();
        }
    }
    None
}

/// Part three: a name given under a name the target does not declare,
/// with no single near name, beside names the target still needs, is one
/// refusal at the stray name, with the target's declaration as `also`;
/// each half alone is still refused.
#[test]
fn a_name_given_wrong_beside_names_still_needed_is_one_refusal() {
    let mut failures = Vec::new();
    for (program, (place_index, case, _)) in by_name_programs() {
        let place = &BY_NAME[place_index];
        // The root's file, and the file the names are given in: the test
        // file, for a place in a test.
        let main = &program.files[0].1;
        let (text, file) = program.files.get(1).map_or((main, "main"), |(_, tests)| (tests, "main.test"));
        let Some(refused) = program.refused() else {
            failures.push(format!("{} compiles:\n{text}", program.name));
            continue;
        };
        // What is refused here, past the lookups spent: not on a line
        // that spends one.
        let spending = |refusal: &&Refusal| {
            refusal.file == "main" && main.lines().nth(refusal.at.start.line as usize - 1).is_some_and(|line| line.trim_start().starts_with("derive spent_"))
        };
        let here: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| !spending(refusal)).collect();
        let word = NO_SINGLE.iter().map(|(_, word)| *word).find(|word| stray_at(text, word, "=").is_some());
        match case {
            Given::MissingOnly => {
                if here.is_empty() {
                    failures.push(format!("{}: nothing refused", program.name));
                }
            }
            Given::UnknownOnly | Given::Both => {
                let Some((line, column)) = word.and_then(|word| stray_at(text, word, "=")) else {
                    failures.push(format!("{}: no stray word written", program.name));
                    continue;
                };
                let at = |refusal: &&&Refusal| refusal.file == file && refusal.at.start.line == line && refusal.at.start.column == column;
                let at_stray: Vec<&&Refusal> = here.iter().filter(|refusal| at(refusal)).collect();
                let elsewhere: Vec<&&Refusal> = here.iter().filter(|refusal| !at(refusal)).collect();
                if at_stray.len() != 1 || !elsewhere.is_empty() {
                    failures.push(format!("{}: expected one refusal at {line}:{column}, found {here:#?}\n{text}", program.name));
                    continue;
                }
                if case == Given::Both && place.needs {
                    let declares =
                        main.lines().enumerate().find_map(|(index, line)| line.find(place.declares).map(|at| (index as u32 + 1, at as u32 + 1)));
                    let found = at_stray[0].also.iter().any(|also| Some((also.at.start.line, also.at.start.column)) == declares);
                    if !found {
                        failures.push(format!("{}: no `also` at `{}`: {:#?}", program.name, place.declares, at_stray[0]));
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Every edit any program here offers, of any kind: put in place alone,
/// the reader refuses nothing on the lines it writes that it did not
/// refuse there before, and its refusal is gone.
#[test]
fn every_edit_offered_reads() {
    let mut failures = Vec::new();
    let mut edits = 0usize;
    let mut programs = wrong_programs();
    programs.extend(corpus());
    programs.extend(edited_programs());
    programs.extend(by_name_programs().into_iter().map(|(program, _)| program));
    programs.push(Program { name: "the kitchen".to_string(), files: support::kitchen_files(), root: "main".to_string(), assets: &[], drawings: &[] });
    for program in &programs {
        let Some(refused) = program.refused() else { continue };
        for refusal in refused.refusals.iter().filter(|refusal| refusal.write.is_some()) {
            let (Some(edit), Some(text)) = (&refusal.write, program.text_of(&refusal.file)) else { continue };
            edits += 1;
            if let Err(problem) = support::edit_reads(text, edit) {
                failures.push(format!("{}: the edit of `{}` {problem}", program.name, refusal.id));
                continue;
            }
            let files: Vec<(String, String)> = program
                .files
                .iter()
                .map(|(path, own)| (path.clone(), if path.strip_suffix(".pr").unwrap_or(path) == refusal.file { support::with_edit(own, edit) } else { own.clone() }))
                .collect();
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            if let Err(again) = compile_with_tests_in(&handed, program.assets, program.drawings, &program.root, &HEADER) {
                let start = support::moved(refusal.at.start, edit);
                if let Some(same) = again.refusals.iter().find(|other| other.id == refusal.id && other.file == refusal.file && other.at.start == start) {
                    failures.push(format!("{}: the edit of `{}` leaves it: {same:#?}", program.name, refusal.id));
                }
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "edits judged: {edits}");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Part five: no program the tests here, the kinds or the corpus reach
/// returns a fault, nor one line of each broken.
#[test]
fn no_program_reaches_a_fault() {
    let mut failures = Vec::new();
    let mut programs = wrong_programs();
    programs.extend(refusals::kinds().map(|kind| Program {
        name: format!("the right program of {}", kind.id),
        files: kind.right.iter().map(|File { path, text }| (path.to_string(), text.to_string())).collect(),
        root: kind.wrong.root.to_string(),
        assets: kind.wrong.assets,
        drawings: kind.wrong.drawings,
    }));
    programs.extend(corpus());
    programs.extend(edited_programs());
    programs.extend(by_name_programs().into_iter().map(|(program, _)| program));
    programs.push(Program { name: "the kitchen".to_string(), files: support::kitchen_files(), root: "main".to_string(), assets: &[], drawings: &[] });
    let mut compiles = 0usize;
    for program in &programs {
        compiles += 1;
        if let Some(refused) = program.refused()
            && !refused.faults.is_empty()
        {
            failures.push(format!("{}: {:#?}", program.name, refused.faults));
        }
        // Each line of the root file broken one way: cut in half.
        let Some((path, text)) = program.files.first() else { continue };
        let lines: Vec<&str> = text.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let cut = line.chars().count() / 2;
            if cut == 0 {
                continue;
            }
            let mut broken: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
            broken[index] = line.chars().take(cut).collect();
            let mut files = program.files.clone();
            files[0] = (path.clone(), broken.join("\n") + "\n");
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            compiles += 1;
            if let Err(refused) = compile_with_tests_in(&handed, program.assets, program.drawings, &program.root, &HEADER)
                && !refused.faults.is_empty()
            {
                failures.push(format!("{} with line {} cut: {:#?}", program.name, index + 1, refused.faults));
            }
        }
    }
    let _ = writeln!(std::io::stderr(), "compiles: {compiles}");
    assert!(failures.is_empty(), "{} faults:\n{}", failures.len(), failures.join("\n"));
}
