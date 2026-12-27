//! A name another file declares at its top, read in a file that does not
//! bring it in (`use.missing`): one refusal for each word a file lacks, at
//! its first read in that file, the earliest in its text, and the other
//! reads of the same word there that can mean a declaration of another
//! file held back. Every program here is compiled with its files in three
//! orders, and gives the same refusals in each. When exactly one top-level declaration of another file can
//! be what the read means, its edit is the one `use` line that brings it
//! in, after the file's last `use` line or at its top; with two or more
//! there is no edit, and the message names them, the same whichever order
//! the files are handed in. An edit removes its own refusal and promises
//! nothing about any other. What stands beneath a refused head is not
//! read.
//!
//! The cases are numbered as the hand-over note numbers them
//! (`case_01_…` to `case_15_…`); the tests after them hold the rest of
//! the contract.

mod support;

use primer_compile::refusals::{Refusal, Refused};
use primer_compile::{Header, compile_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "uses", version: 1 };

type Answer = Result<(primer_plan::Plan, Vec<primer_compile::CompiledTest>), Refused>;
type Files = Vec<(String, String)>;

/// Every compile of this file's programs: the same refusals whatever
/// order the files are handed in ([`support::in_every_order`]).
fn compile(files: &[(&str, &str)]) -> Answer {
    support::in_every_order(files, |files| compile_with_tests(files, "main", &HEADER))
}

fn crate_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

/// Stillwater's five files, the root first, without its test file: a
/// word its tests read that the root's file lacks is refused in the test
/// file with no edit, and these tests follow the edits back.
fn stillwater() -> Files {
    ["main", "paywall", "plan-card", "screens", "done"]
        .iter()
        .map(|file| {
            let path = crate_dir().join(format!("fixtures/stillwater/{file}.pr"));
            (format!("{file}.pr"), std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())))
        })
        .collect()
}

fn files(list: &[(&str, &str)]) -> Files {
    list.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect()
}

fn handed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect()
}

fn compiled(files: &[(String, String)]) -> Answer {
    compile(&handed(files))
}

/// `files` with the lines of `file` that `drop` holds taken out.
fn without(files: &[(String, String)], file: &str, drop: &[&str]) -> Files {
    files
        .iter()
        .map(|(path, text)| {
            if path != file {
                return (path.clone(), text.clone());
            }
            let kept: Vec<&str> = text.split_inclusive('\n').filter(|line| !drop.contains(&line.trim_end_matches('\n'))).collect();
            (path.clone(), kept.concat())
        })
        .collect()
}

/// `files` with `text` put at the top of `file`.
fn with_top(files: &[(String, String)], file: &str, text: &str) -> Files {
    files.iter().map(|(path, body)| (path.clone(), if path == file { format!("{text}{body}") } else { body.clone() })).collect()
}

/// The refusals of `files`, every place of which covers text.
fn refusals(files: &[(String, String)]) -> Vec<Refusal> {
    match compiled(files) {
        Ok(_) => panic!("expected a refusal"),
        Err(refused) => {
            support::assert_places(&refused, &handed(files), "main");
            refused.refusals
        }
    }
}

/// The `use.missing` refusals of a compile.
fn lacking(answer: &Answer) -> Vec<Refusal> {
    match answer {
        Ok(_) => Vec::new(),
        Err(refused) => refused.refusals.iter().filter(|refusal| refusal.id == "use.missing").cloned().collect(),
    }
}

/// The one line an edit puts in: an edit puts in exactly one line, a
/// `use` of exactly one name.
fn line_of(refusal: &Refusal) -> String {
    let edit = refusal.write.as_ref().unwrap_or_else(|| panic!("an edit: {refusal:#?}"));
    assert_eq!(edit.at.start, edit.at.end, "an edit takes nothing out: {refusal:#?}");
    let lines: Vec<&str> = edit.text.split('\n').filter(|line| !line.is_empty()).collect();
    assert_eq!(lines.len(), 1, "one line: {refusal:#?}");
    assert_eq!(edit.text.matches('\n').count(), 1, "one line break: {refusal:#?}");
    let line = lines[0];
    let rest = line.strip_prefix("use ").unwrap_or_else(|| panic!("a use line: {refusal:#?}"));
    let (name, _) = rest.split_once(" from ").unwrap_or_else(|| panic!("a use line: {refusal:#?}"));
    assert!(!name.contains(',') && !name.contains(' '), "one name: {refusal:#?}");
    line.to_string()
}

/// The word a refusal is at, in the files.
fn word_at(files: &[(String, String)], refusal: &Refusal) -> String {
    let text = &files.iter().find(|(path, _)| path.strip_suffix(".pr") == Some(refusal.file.as_str())).expect("the file refused").1;
    let line = text.lines().nth(refusal.at.start.line as usize - 1).expect("the line");
    line.chars().skip(refusal.at.start.column as usize - 1).take((refusal.at.end.column - refusal.at.start.column) as usize).collect()
}

/// Applies the edit of `refusal` alone: its refusal is gone, and no
/// `use.missing` of that file is of the word it was of.
fn assert_alone(files: &[(String, String)], refusal: &Refusal) -> (Files, Answer) {
    line_of(refusal);
    let (edited, answer) = support::run_edit(&handed(files), refusal, compile).expect("an edit");
    let word = word_at(files, refusal);
    for other in lacking(&answer).iter().filter(|other| other.file == refusal.file) {
        assert_ne!(word_at(&edited, other), word, "refused again: {other:#?}");
    }
    (edited, answer)
}

/// What one compile is expected to refuse: each word with the line its
/// edit puts in, or `None` where there is no edit.
type Step<'s> = &'s [(&'s str, Option<&'s str>)];

/// Compiles `files` once for each step: each compile's refusals are
/// exactly the step's, all `use.missing`, at those words with those
/// lines; each edit is right alone, and all of them together are the
/// next compile's files. Gives the files after the last step and what
/// compiling them gives.
fn steps(files: &[(String, String)], steps: &[Step<'_>]) -> (Files, Answer) {
    let mut files = files.to_vec();
    for (number, step) in steps.iter().enumerate() {
        let refusals = refusals(&files);
        let mut got: Vec<(String, Option<String>)> = Vec::new();
        for refusal in &refusals {
            assert_eq!(refusal.id, "use.missing", "step {number}: {refusals:#?}");
            got.push((word_at(&files, refusal), refusal.write.as_ref().map(|_| line_of(refusal))));
        }
        got.sort();
        let mut want: Vec<(String, Option<String>)> = step.iter().map(|(word, line)| (word.to_string(), line.map(str::to_string))).collect();
        want.sort();
        assert_eq!(got, want, "step {number}: {refusals:#?}");
        for refusal in &refusals {
            if refusal.write.is_some() {
                let _ = assert_alone(&files, refusal);
            }
        }
        files = files
            .iter()
            .map(|(path, text)| {
                let mut text = text.clone();
                for refusal in refusals.iter().filter(|refusal| path.strip_suffix(".pr") == Some(refusal.file.as_str())) {
                    if let Some(edit) = &refusal.write {
                        text = support::with_edit(&text, edit);
                    }
                }
                (path.clone(), text)
            })
            .collect();
    }
    let answer = compiled(&files);
    (files, answer)
}

/// The `use.missing` refusals of `files`, the same whichever order the
/// files are handed in: the order given, and reversed. Each refusal's
/// other places are held in the order written.
fn the_same_in_either_order(files: &[(String, String)]) -> Vec<Refusal> {
    let reversed: Files = files.iter().rev().cloned().collect();
    let sorted = |mut refusals: Vec<Refusal>| {
        refusals.sort_by(|x, y| (&x.file, x.at.start.line, x.at.start.column).cmp(&(&y.file, y.at.start.line, y.at.start.column)));
        refusals
    };
    let given = sorted(lacking(&compiled(files)));
    assert_eq!(given, sorted(lacking(&compiled(&reversed))));
    given
}

/// A root whose stack shows `row`, and `body` after its view.
fn presenting(row: &str, body: &str) -> String {
    format!(
        "routes nav\n  done \"/done\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"done\"))\n  action finish\n    exit\n  view\n    for e in stack(nav) key=e.id\n      {row}\n{body}"
    )
}

const DONE: &str = "component Done\n  props\n    value: number\n    close: action\n";
const NUMBERS: &str = "fn twice(x: number): number = x * 2\nfn price_of(a: number, b: number): number = b\n";
const PLANS: &str = "fn choose(p: enum<\"annual\", \"monthly\">): boolean = p == \"annual\"\n";
/// A function and a fact of one name, each in a file of its own.
const SUMS: &str = "fn total(x: number): number = x\n";
const FACTS: &str = "derive total = 1\n";

// ---- The fifteen cases ------------------------------------------------------

/// 1. A row of the stack whose component the file lacks, with a name it
/// lacks in its arguments: the component is refused with its line, and
/// what the row gives is not read; the next compile refuses `twice` with
/// its line.
#[test]
fn case_01_a_lacking_route_component_hides_its_arguments() {
    let main = presenting("Done(value=twice(1), close=finish)", "");
    let program = files(&[("main.pr", &main), ("done.pr", DONE), ("numbers.pr", NUMBERS)]);
    let (_, answer) = steps(&program, &[
        &[("Done", Some("use Done from \"done\""))],
        &[("twice", Some("use twice from \"numbers\""))],
    ]);
    assert!(answer.is_ok(), "{answer:#?}");
}

/// 2. A value of an enum written bare, given to a callee the file lacks:
/// the callee is refused, and what it is given is not read; the next
/// compile reads `annual` where the enum is wanted, and says to quote it,
/// bringing nothing in.
#[test]
fn case_02_a_value_beneath_a_lacking_callee_is_read_next() {
    let program = files(&[("main.pr", "component App\n  derive x = choose(annual)\n"), ("plans.pr", PLANS)]);
    let (edited, answer) = steps(&program, &[&[("choose", Some("use choose from \"plans\""))]]);
    let refused = answer.expect_err("the bare value is reported next");
    support::assert_places(&refused, &handed(&edited), "main");
    let found: Vec<(&str, String)> = refused.refusals.iter().map(|refusal| (refusal.id, word_at(&edited, refusal))).collect();
    assert_eq!(found, [("value.unquoted", "annual".to_string())], "{refused:#?}");
}

/// 3. A declaring file whose path holds marks quoted text gives a meaning
/// to: the line quotes the path so it reads back as that path, and the
/// edited program compiles.
#[test]
fn case_03_a_path_with_marks_is_written_so_it_reads_back() {
    for (path, line) in [
        ("${done}", "use Done from \"\\${done}\""),
        ("$done", "use Done from \"$done\""),
        ("do\"ne", "use Done from \"do\\\"ne\""),
        ("do\\ne", "use Done from \"do\\\\ne\""),
        ("a\\${b}", "use Done from \"a\\\\\\${b}\""),
        ("do\nne", "use Done from \"do\\nne\""),
    ] {
        let main = presenting("Done(value=1, close=finish)", "");
        let program = files(&[("main.pr", &main), (&format!("{path}.pr"), DONE)]);
        let refusals = refusals(&program);
        assert_eq!(refusals.len(), 1, "{path}: {refusals:#?}");
        assert_eq!((refusals[0].id, line_of(&refusals[0]).as_str()), ("use.missing", line), "{path}: {refusals:#?}");
        let (_, answer) = assert_alone(&program, &refusals[0]);
        assert!(answer.is_ok(), "{path}: {answer:#?}");
    }
}

/// 4. A lambda's parameter beside a call of the same name: the call is a
/// read the file lacks, refused once its callee is brought in; the
/// lambda's body is the parameter, and is never brought in. Outside a
/// view the value with `=>` is refused where it stands, beside the call,
/// and nothing in it is read.
#[test]
fn case_04_a_lambda_parameter_is_never_brought_in() {
    for (derive, call) in [("price_of(twice(2), twice => twice)", 26), ("price_of(twice => twice, twice(2))", 42)] {
        let program = files(&[("main.pr", &format!("component App\n  derive cost = {derive}\n")), ("numbers.pr", NUMBERS)]);
        let (edited, _) = steps(&program, &[&[("price_of", Some("use price_of from \"numbers\""))]]);
        let refusals = refusals(&edited);
        let lacked: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id == "use.missing").collect();
        let [only] = lacked.as_slice() else { panic!("one read lacked: {refusals:#?}") };
        assert_eq!((word_at(&edited, only), only.at.start.column), ("twice".to_string(), call), "{refusals:#?}");
        assert_eq!(line_of(only), "use twice from \"numbers\"");
        let _ = assert_alone(&edited, only);
        assert!(refusals.iter().all(|refusal| refusal.id == "use.missing" || refusal.id == "value.misplaced"), "{refusals:#?}");
    }
}

// Cases 5, 8, 11 and 14 read the values of enums as names, and went with
// them: a value of an enum is quoted text, which no `use` brings in.

// Case 7 is a probe of work: `one_name_many_files_declare_read_many_times`
// in `check_work.rs`.

// Case 9, that the plan's names stay as main writes them, is
// `a_fact_named_by_a_read_holding_an_escaped_value_mark` in `emit.rs`;
// the `use` path's own writer is case 3.

/// 10. One spelling read by two places, each of which takes a declaration
/// of it in another file, a different one: the first read decides what the
/// word is for the file, the second is held back, and the next compile
/// reports it, by what it is once the first is brought in.
#[test]
fn case_10_the_first_read_decides() {
    let main = "component App\n  derive a = total(1)\n  derive b = total + 1\n";
    let program = files(&[("main.pr", main), ("sums.pr", SUMS), ("facts.pr", FACTS)]);
    let refusals = refusals(&program);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!((refusals[0].at.start.line, line_of(&refusals[0]).as_str()), (2, "use total from \"sums\""), "{refusals:#?}");
    let (edited, answer) = assert_alone(&program, &refusals[0]);
    let refused = answer.expect_err("the second read is reported next");
    support::assert_places(&refused, &handed(&edited), "main");
    assert!(refused.refusals.iter().all(|refusal| refusal.id != "use.missing"), "{refused:#?}");
    assert!(refused.refusals.iter().any(|refusal| refusal.at.start.line == 4 && word_at(&edited, refusal) == "total"), "{refused:#?}");
}

/// 10, the first read by place. The first read of a word in a file is the
/// one earliest in its text, whatever order the checker visits reads in:
/// a fact another file reads is checked first when that file is handed in
/// first, and the refusal stays at the earliest read with its line.
#[test]
fn case_10_the_first_read_is_the_earliest_in_the_text() {
    let main = "derive a = total(1)\nderive b = total + 1\ncomponent App\n";
    let program = files(&[("main.pr", main), ("sums.pr", SUMS), ("facts.pr", FACTS), ("extra.pr", "use b from \"main\"\nderive c = b\n")]);
    for order in [program.clone(), program.iter().rev().cloned().collect()] {
        let refusals = refusals(&order);
        let lacked: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id == "use.missing").collect();
        let [only] = lacked.as_slice() else { panic!("one word lacked: {refusals:#?}") };
        assert_eq!((only.at.start.line, line_of(only).as_str()), (1, "use total from \"sums\""), "{refusals:#?}");
    }
}

// Case 13 is a probe of work in `check_work.rs`:
// `one_name_many_files_declare_and_many_read`. Case 12 brought in an enum,
// and went with it.

/// 15. A name the reading file declares itself but cannot read where it
/// is written: the file has the name, so a `use` would not help, and the
/// read gets the ordinary refusal.
#[test]
fn case_15_a_name_the_file_has_is_never_lacked() {
    let program = files(&[
        ("main.pr", "shape Got\n  ok: boolean\nsend buy(): Got  needs client\nfn f(): number = buy()\ncomponent App\n"),
        ("other.pr", "fn buy(): number = 1\n"),
    ]);
    let refusals = refusals(&program);
    assert!(refusals.iter().all(|refusal| refusal.id != "use.missing"), "{refusals:#?}");
    assert!(refusals.iter().any(|refusal| refusal.id == "name.unknown" && word_at(&program, refusal) == "buy"), "{refusals:#?}");
}

// ---- The rest of the contract -----------------------------------------------

/// A word read three times in a file: one refusal, at its first read
/// where it can mean a declaration of another file; the other such read is
/// held back. The read as a value, where nothing of another file can be
/// what it means, gets the place's own answer, whatever order the reads
/// are visited in.
#[test]
fn a_word_read_again_is_held_back() {
    let program = files(&[
        ("main.pr", "component App\n  derive c = twice\n  derive a = twice(1)\n  derive b = twice(2)\n"),
        ("numbers.pr", NUMBERS),
    ]);
    let refusals = refusals(&program);
    let found: Vec<(&str, u32)> = refusals.iter().map(|refusal| (refusal.id, refusal.at.start.line)).collect();
    assert_eq!(found, [("name.unknown", 2), ("use.missing", 3)], "{refusals:#?}");
    let lacked = refusals.iter().find(|refusal| refusal.id == "use.missing").expect("lacked");
    let (edited, answer) = assert_alone(&program, lacked);
    // The read as a value is reported, once the function is brought in,
    // by what it is.
    let refused = answer.expect_err("a function read as a value");
    support::assert_places(&refused, &handed(&edited), "main");
    assert_eq!(refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["name.wrong_role"], "{refused:#?}");
}

/// Each file's words are its own: a word two files lack is refused in
/// each.
#[test]
fn each_file_refuses_its_own_words() {
    let program = files(&[
        ("main.pr", &presenting("Card(close=finish)", "  derive two = twice(1)\n")),
        ("card.pr", "component Card\n  props\n    close: action\n  derive two = twice(1)\n"),
        ("numbers.pr", NUMBERS),
    ]);
    let refusals = refusals(&program);
    let mut found: Vec<(&str, String)> = refusals.iter().map(|refusal| (refusal.file.as_str(), word_at(&program, refusal))).collect();
    found.sort();
    assert_eq!(found, [("card", "twice".to_string()), ("main", "Card".to_string()), ("main", "twice".to_string())], "{refusals:#?}");
    for refusal in &refusals {
        let _ = assert_alone(&program, refusal);
    }
}

/// The line goes after the file's last `use` line, or at the top of a
/// file with none; the lines put in by successive compiles give the plan
/// of the program with the lines written by hand in another order.
#[test]
fn the_line_goes_after_the_last_use_or_at_the_top() {
    let stillwater = stillwater();
    let plan = compiled(&stillwater).expect("Stillwater compiles").0;
    let program = without(&stillwater, "main.pr", &["use Offer, Thanks from \"screens\"", "use Done from \"done\""]);
    let refusals = refusals(&program);
    assert!(refusals.len() > 1, "{refusals:#?}");
    for refusal in &refusals {
        // After `use Paywall, Choice from "paywall"`, the fifth line.
        let edit = refusal.write.as_ref().expect("an edit");
        assert_eq!(edit.at.start.line, 5, "{refusal:#?}");
    }
    let (_, answer) = steps(&program, &[&[
        ("Done", Some("use Done from \"done\"")),
        ("Offer", Some("use Offer from \"screens\"")),
        ("Thanks", Some("use Thanks from \"screens\"")),
    ]]);
    assert_eq!(answer.expect("the edits compile").0, plan);

    let main = presenting("Done(value=1, close=finish)", "  derive two = twice(1)\n");
    let program = files(&[("main.pr", &main), ("done.pr", DONE), ("numbers.pr", NUMBERS)]);
    for refusal in &self::refusals(&program) {
        let edit = refusal.write.as_ref().expect("an edit");
        assert_eq!((edit.at.start.line, edit.at.start.column), (1, 1), "{refusal:#?}");
    }
    let by_hand = with_top(&program, "main.pr", "use twice from \"numbers\"\nuse Done from \"done\"\n");
    let plan = compiled(&by_hand).expect("the lines by hand compile").0;
    let (_, answer) = steps(&program, &[&[("Done", Some("use Done from \"done\"")), ("twice", Some("use twice from \"numbers\""))]]);
    assert_eq!(answer.expect("the edits compile").0, plan);
}

/// Stillwater's root without its `use` lines for a library and two of its
/// own files: a refusal for each word it lacks, once each, the same in
/// either order, each edit right alone, and the edits of successive
/// compiles give Stillwater's plan.
#[test]
fn stillwater_gets_its_lines_back() {
    let stillwater = stillwater();
    let plan = compiled(&stillwater).expect("Stillwater compiles").0;
    let dropped = ["use product, purchase, restore, Purchase from \"nux/store\"", "use Offer, Thanks from \"screens\"", "use Done from \"done\""];
    let mut program = without(&stillwater, "main.pr", &dropped);
    let mut compiles = 0;
    loop {
        compiles += 1;
        assert!(compiles < 8, "the edits do not reach a plan");
        let answer = compiled(&program);
        let Err(refused) = &answer else { break };
        support::assert_places(refused, &handed(&program), "main");
        let refusals = &refused.refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "use.missing" && refusal.write.is_some()), "{refusals:#?}");
        let mut words: Vec<String> = refusals.iter().map(|refusal| word_at(&program, refusal)).collect();
        words.sort();
        let before = words.len();
        words.dedup();
        assert_eq!(words.len(), before, "a word refused twice: {refusals:#?}");
        assert_eq!(the_same_in_either_order(&program).len(), refusals.len());
        for refusal in refusals {
            let _ = assert_alone(&program, refusal);
        }
        let main = program.iter().position(|(path, _)| path == "main.pr").expect("main");
        let mut text = program[main].1.clone();
        for refusal in refusals {
            text = support::with_edit(&text, refusal.write.as_ref().expect("an edit"));
        }
        program[main].1 = text;
    }
    assert_eq!(compiled(&program).expect("the edits compile").0, plan);
}

/// Beneath a head refused for another reason (a callee nothing declares,
/// an action given more values than it takes, a tag that is not one),
/// nothing is read: no `use.missing` names a word that stands only there.
#[test]
fn names_beneath_a_refused_head_are_not_read() {
    let main = presenting(
        "Card(close=finish)",
        "  derive cost = nothing_here(twice(1))\n  action start\n    finish(twice(2))\n\ncomponent Card\n  props\n    close: action\n  view\n    column\n      nothing_here gap=twice(2)\n        text twice(3)\n",
    );
    let program = files(&[("main.pr", &main), ("numbers.pr", NUMBERS)]);
    let refused = compiled(&program).expect_err("refused");
    support::assert_places(&refused, &handed(&program), "main");
    assert!(refused.refusals.iter().all(|refusal| refusal.id != "use.missing"), "{refused:#?}");
}

/// A name two other files declare at their top: no edit, each declaration
/// among the refusal's other places, the same in either order.
#[test]
fn a_name_two_files_declare_gets_no_edit() {
    let main = presenting("Done(value=1, close=finish)", "");
    let program = files(&[("main.pr", &main), ("done.pr", DONE), ("other.pr", DONE)]);
    let refusals = the_same_in_either_order(&program);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(refusals[0].write.is_none(), "{refusals:#?}");
    let named: Vec<&str> = refusals[0].also.iter().map(|place| place.file.as_str()).collect();
    assert_eq!(named, ["done", "other"], "{refusals:#?}");
}

/// A word another file declares, which the reading file names in any
/// namespace, by the one test of what names something in the file
/// (`Checker::names_here`), whose namespaces are listed here as its doc
/// lists them: never lacked, whatever else the read is answered. Each
/// program with the name changed to one the file does not have lacks the
/// word, and gets the edit that brings it in, so the name alone takes the
/// refusal away. Every candidate is a declaration of the word itself, so
/// the name a `use` line brings in is the word read: a file that names it
/// has nothing lacked, and no `use` line it would take is ever turned
/// away for a name the file has.
#[test]
fn a_name_the_file_has_in_any_namespace_is_never_lacked() {
    // `@` is the word read, `total`, or another name.
    let namespaces: &[(&str, &str)] = &[
        ("what the action receives", "component App\n  state x = 1\n  action set(@: number)\n    x = total(1)\n"),
        ("what the function receives", "fn f(@: number): number = total(1)\ncomponent App\n"),
        ("the component's members", "component App\n  state @ = 1\n  derive x = total(1)\n"),
        ("the file's own declarations", "fn @(y: number): number = y\ncomponent App\n  derive x = total(1)\n"),
        ("what the file's `use` lines bring in", "use @ from \"sums\"\ncomponent App\n  derive x = total(1)\n"),
    ];
    let sums = "fn total(x: number): number = x\nfn spare(x: number): number = x\n";
    for &(namespace, main) in namespaces {
        let held = files(&[("main.pr", main.replace('@', "total").as_str()), ("sums.pr", sums)]);
        let lacked = lacking(&compiled(&held));
        assert!(lacked.is_empty(), "{namespace}: {lacked:#?}");

        let free = files(&[("main.pr", main.replace('@', "spare").as_str()), ("sums.pr", sums)]);
        let refusals = refusals(&free);
        let lacked: Vec<&Refusal> = refusals.iter().filter(|refusal| refusal.id == "use.missing").collect();
        let [only] = lacked.as_slice() else { panic!("{namespace}: one word lacked: {refusals:#?}") };
        assert_eq!((word_at(&free, only).as_str(), line_of(only).as_str()), ("total", "use total from \"sums\""), "{namespace}: {only:#?}");
        assert_alone(&free, only);
    }
}

/// The text form shows the line an edit puts in, after `write:`.
#[test]
fn the_text_form_shows_the_line_put_in() {
    let program = without(&stillwater(), "main.pr", &["use Done from \"done\""]);
    let refused = compiled(&program).expect_err("refused");
    let rendered = refused.text(&handed(&program));
    let shown: Vec<&str> = rendered.lines().filter_map(|line| line.strip_prefix("  write: ")).collect();
    assert_eq!(shown, ["use Done from \"done\""], "{rendered}");
}

/// The connector fixture with an owner on each contact, `shape Owner`
/// declared in `crm.pr` beside it, so a file that brings in `Contact` and
/// not `Owner` lacks `Owner` when a step writes one out, and `tests` as its
/// test file. With `booking`, `book_call` and its steps move to
/// `booking.pr`, which the root brings it in from, so a `call` test finds
/// its other steps' names in a file that is neither the test file nor the
/// root's.
fn owned_connector(booking: bool, tests: &str) -> Files {
    let main = include_str!("../fixtures/connector/main.pr");
    let crm = include_str!("../fixtures/connector/crm.pr").replace("shape Contact\n  id: string\n", "shape Owner\n  name: string\n\nshape Contact\n  id: string\n  owner: option<Owner>\n");
    if !booking {
        return files(&[("main.pr", main), ("main.test.pr", tests), ("crm.pr", crm.as_str())]);
    }
    let (head, rest) = main.split_once("\n\ncomponent Offer").expect("the root after the send");
    let send = head
        .strip_prefix("use create_contact, post_message, Contact from \"crm\"\n\nroutes nav\n  demo \"/\"\n\nevent client offer_requested()\n\n")
        .expect("the send after the `use` line, the table and the event");
    let main = format!("use book_call from \"booking\"\nuse Contact from \"crm\"\n\nroutes nav\n  demo \"/\"\n\nevent client offer_requested()\n\ncomponent Offer{rest}");
    let booking = format!("use create_contact, post_message, Contact from \"crm\"\n\n{send}\n");
    files(&[("main.pr", main.as_str()), ("main.test.pr", tests), ("booking.pr", booking.as_str()), ("crm.pr", crm.as_str())])
}

/// A shape a test file's step writes out that the file its names are
/// found in does not bring in: refused in the test file, where it is
/// written, with no edit (a test file has no `use` line), and a fix that
/// names the file to bring it into. Doing what the fix says compiles.
fn assert_lacked_in_test_file(program: &[(String, String)], names: &str) {
    let refusals = refusals(program);
    let [only] = refusals.as_slice() else { panic!("one refusal: {refusals:#?}") };
    assert_eq!((only.id, only.file.as_str(), word_at(program, only).as_str()), ("use.missing", "main.test", "Owner"), "{only:#?}");
    assert!(only.write.is_none(), "no edit into the test file: {only:#?}");
    assert!(only.fix.contains(&format!("`{names}.pr`")) && only.fix.contains("use Owner from \"crm\""), "{only:#?}");
    assert!(!only.fix.contains("this file") && !only.message.contains("this file"), "{only:#?}");
    let followed = with_top(program, &format!("{names}.pr"), "use Owner from \"crm\"\n");
    assert!(compiled(&followed).is_ok(), "{:#?}", compiled(&followed).err());
}

/// A person's test in a test file answers a send with a shape the root's
/// file does not bring in: the fix names `main.pr`.
#[test]
fn a_shape_a_test_file_lacks_is_brought_into_the_root_s_file() {
    let tests = "test \"a tap books once\"\n  event offer_requested\n  tap \"book\"\n  book_call answers id=\"c_1\" owner=Owner(name=\"Ana\")\n  expect state booked != none\n";
    let program = owned_connector(false, tests);
    assert_lacked_in_test_file(&program, "main");
}

/// A `call` test in a test file answers a call the send's steps make with
/// a shape the send's own file does not bring in: the fix names
/// `booking.pr`, the file its steps' names are found in, neither the test
/// file nor the root's.
#[test]
fn a_shape_a_call_test_lacks_is_brought_into_the_send_s_file() {
    let tests = "test \"booking makes the contact, then tells sales\"\n  call book_call email=\"ana@example.com\"\n  create_contact answers id=\"c_1\" owner=Owner(name=\"Ana\")\n  expect sent post_message channel=\"#sales\"\n";
    let program = owned_connector(true, tests);
    assert_lacked_in_test_file(&program, "booking");
}
