//! The compiler's warnings: the two forms a [`Warnings`] value is written
//! in, the table of kinds (`warnings::ALL`), and the one emitter run that
//! gives them beside the plan.
//!
//! - The forms are held to a refusal's, built from the same fields: a
//!   warning is laid out as a refusal is, the word for one before its id,
//!   and its JSON has a refusal's fields in a refusal's order, less
//!   `repeats`. Each is also held to its text, written out by hand.
//! - Every kind is earned by its own row, as a refusal's is
//!   (`tests/kinds.rs`): its warned program compiles and gets exactly one
//!   warning, of its id, at the place the row marks; its quiet program
//!   compiles with none; the warning's edit put in place gives the quiet
//!   program exactly; its rule, fix and files are not empty and its two
//!   programs differ; and no id is another kind's, of a warning or of a
//!   refusal. A row built here, in no table, shows those checks fail.
//! - One run of the emitter gives what the two runs `nux check` made
//!   before gave, for every program of the compile fixtures.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use primer_compile::refusals::{self, Edit, File, Mark, Place, Refusal, Refused, Stage};
use primer_compile::syntax::{Pos, Span};
use primer_compile::warnings::{self, Example, Kind, Warning, Warnings};
use primer_compile::{CheckOptions, Header, check_in, check_with_options, emit_with_names, emit_with_server, emit_with_warnings};

const HEADER: Header<'static> = Header { app: "app", experience: "warnings", version: 1 };

const MAIN: &str = "component App\n  state plan = \"monthly\"\n  state é = 2\n";
const OTHER: &str = "component Other\n  state x = 1\n";

fn files() -> [(&'static str, &'static str); 2] {
    [("main.pr", MAIN), ("other.pr", OTHER)]
}

fn span(line: u32, column: u32, end_line: u32, end_column: u32) -> Span {
    Span::new(Pos::new(line, column), Pos::new(end_line, end_column))
}

/// Warnings that use every field: an edit at the end of a line, other
/// places in two files, a place after a character of two bytes, and text
/// that JSON must escape.
fn sample() -> Warnings {
    Warnings {
        warnings: vec![
            Warning {
                id: "example.made_up",
                file: "main".to_string(),
                at: span(2, 9, 2, 13),
                message: "`plan` is not saved".to_string(),
                write: Some(Edit { at: span(2, 25, 2, 25), text: "  persist".to_string() }),
                fix: "Write `persist` last on `state plan`.".to_string(),
                also: vec![
                    Place { file: "other".to_string(), at: span(2, 9, 2, 10), note: "the other \"x\"".to_string() },
                    Place { file: "main".to_string(), at: span(1, 11, 1, 14), note: "and here".to_string() },
                ],
            },
            Warning {
                id: "example.made_up",
                file: "main".to_string(),
                at: span(3, 11, 3, 12),
                message: "a tab\t and a backslash \\".to_string(),
                write: None,
                fix: "a fix".to_string(),
                also: Vec::new(),
            },
        ],
        more: 3,
    }
}

/// The same fields, as refusals.
fn as_refused(warnings: &Warnings) -> Refused {
    let refusals = warnings
        .warnings
        .iter()
        .map(|Warning { id, file, at, message, write, fix, also }| Refusal {
            id,
            file: file.clone(),
            at: *at,
            message: message.clone(),
            write: write.clone(),
            fix: fix.clone(),
            also: also.clone(),
            repeats: 0,
            written: None,
            path: Vec::new(),
            ways: 1,
        })
        .collect();
    Refused { refusals, faults: Vec::new(), more: 0, stage: Stage::Checking, ran_out: false }
}

/// Each warning is laid out as a refusal with its fields is, the word for
/// one between its place and its id, then an empty line; with no kind in
/// the table, no rule follows.
#[test]
fn the_text_form_lays_a_warning_out_as_a_refusal() {
    let warnings = sample();
    let text = warnings.text(&files());
    let refused = as_refused(&warnings).text(&files());
    // The refusals' blocks: everything before their count line.
    let blocks = refused.rsplit_once("\n\n").map(|(blocks, _)| format!("{blocks}\n\n")).unwrap();
    let headed = blocks.replace(" example.made_up\n", &format!(" {} example.made_up\n", warnings::WORD));
    assert_eq!(text, headed);
    let expected = "\
main.pr:2:9 warning example.made_up
  2 |   state plan = \"monthly\"
    |         ^^^^
  `plan` is not saved
  write: state plan = \"monthly\"  persist
  fix: Write `persist` last on `state plan`.
  other.pr:2:9 the other \"x\"
  main.pr:1:11 and here

main.pr:3:11 warning example.made_up
  3 |   state é = 2
    |           ^
  a tab  and a backslash \\
  fix: a fix

";
    assert_eq!(text, expected);
    assert_eq!(Warnings::default().text(&files()), "");
}

/// The JSON form is a list, each warning with a refusal's fields in a
/// refusal's order, less `repeats`, and its kind's rule, `null` for an id
/// with no kind.
#[test]
fn the_json_form_has_a_refusals_fields_less_repeats() {
    let warnings = sample();
    let json = warnings.json();
    let refused = as_refused(&warnings).json();
    let listed = refused.strip_prefix("{\"stage\":\"checking\",\"ran_out\":false,\"more\":0,\"refusals\":").unwrap().strip_suffix(",\"faults\":[]}").unwrap();
    assert_eq!(json, listed.replace(",\"repeats\":0,", ","));
    assert_eq!(
        json,
        "[{\"id\":\"example.made_up\",\"file\":\"main\",\"start\":{\"line\":2,\"column\":9},\"end\":{\"line\":2,\"column\":13},\"message\":\"`plan` is not saved\",\"write\":{\"start\":{\"line\":2,\"column\":25},\"end\":{\"line\":2,\"column\":25},\"text\":\"  persist\"},\"fix\":\"Write `persist` last on `state plan`.\",\"also\":[{\"file\":\"other\",\"start\":{\"line\":2,\"column\":9},\"end\":{\"line\":2,\"column\":10},\"note\":\"the other \\\"x\\\"\"},{\"file\":\"main\",\"start\":{\"line\":1,\"column\":11},\"end\":{\"line\":1,\"column\":14},\"note\":\"and here\"}],\"rule\":null},{\"id\":\"example.made_up\",\"file\":\"main\",\"start\":{\"line\":3,\"column\":11},\"end\":{\"line\":3,\"column\":12},\"message\":\"a tab\\t and a backslash \\\\\",\"write\":null,\"fix\":\"a fix\",\"also\":[],\"rule\":null}]"
    );
    assert_eq!(Warnings::default().json(), "[]");
}

/// What a count line says: one, several, and several past the cap; and
/// nothing, with none. With no kind in the table, no line names
/// `nux explain`.
#[test]
fn the_count_says_how_many_were_found() {
    let one = Warnings { warnings: sample().warnings[..1].to_vec(), more: 0 };
    assert_eq!(one.count().as_deref(), Some("1 warning, which fails nothing: read it above."));
    let two = Warnings { more: 0, ..sample() };
    assert_eq!(two.count().as_deref(), Some("2 warnings, which fail nothing: read them above."));
    assert_eq!(sample().count().as_deref(), Some("5 warnings, 2 shown above. They fail nothing."));
    assert_eq!(Warnings::default().count(), None);
    assert_eq!(sample().explain(), None);
}

/// The path of the crate, where its fixtures are.
fn crate_dir() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

/// For every folder of the compile fixtures with a `main.pr`, the one run
/// `nux check` makes gives the plan, the server program and the tests
/// `emit_with_server` gives, and the names `emit_with_names` gives; or,
/// refused, what `emit_with_server` refuses, and no warning.
#[test]
fn one_run_gives_what_the_two_runs_gave() {
    let mut folders: Vec<PathBuf> = fs::read_dir(crate_dir().join("fixtures")).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.join("main.pr").is_file()).collect();
    folders.sort();
    let mut compiled = 0;
    for folder in &folders {
        let mut owned: Vec<(String, String)> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "pr"))
            .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), fs::read_to_string(&path).unwrap()))
            .collect();
        owned.sort();
        let handed: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let Ok(program) = check_in(&handed, &[], &[], "main") else { continue };
        let (one, warnings) = emit_with_warnings(&program, &handed, &HEADER);
        match (one, emit_with_server(&program, &HEADER)) {
            (Ok((plan, server, tests, names)), Ok(two)) => {
                compiled += 1;
                assert!((plan, server, tests) == two, "{}: the plan, server or tests differ", folder.display());
                let (_, named) = emit_with_names(&program, &HEADER).unwrap_or_else(|refused| panic!("{}: {refused:#?}", folder.display()));
                assert!(names == named, "{}: the names differ", folder.display());
                assert_eq!(warnings, Warnings::default(), "{}", folder.display());
            }
            (Err(one), Err(two)) => {
                assert_eq!(one, two, "{}", folder.display());
                assert_eq!(warnings, Warnings::default(), "{}", folder.display());
            }
            (one, two) => panic!("{}: one run gives {:?}, two gave {:?}", folder.display(), one.err(), two.err()),
        }
    }
    eprintln!("{compiled} of {} folders compiled", folders.len());
    assert!(compiled > folders.len() / 2, "{compiled} of {} folders compiled", folders.len());
}

/// The files as the compiler takes them.
fn handed(files: &[File]) -> Vec<(&'static str, &'static str)> {
    files.iter().map(|File { path, text }| (*path, *text)).collect()
}

/// The span the row marks, worked out from the file's text alone.
fn marked(files: &[File], mark: &Mark) -> Option<Span> {
    let source = files.iter().find(|file| file.path.strip_suffix(".pr").unwrap_or(file.path) == mark.file)?.text;
    let (offset, _) = source.match_indices(mark.text).nth(mark.nth)?;
    let past = |start: Pos, text: &str| text.chars().fold(start, |at, c| if c == '\n' { Pos::new(at.line + 1, 1) } else { Pos::new(at.line, at.column + 1) });
    let start = past(Pos::new(1, 1), &source[..offset]);
    Some(Span::new(start, past(start, mark.text)))
}

/// A program compiled as `nux check` compiles it: its warnings, or what
/// refused it.
fn warned(files: &[File], example: &Example) -> Result<Warnings, String> {
    let handed = handed(files);
    let program = check_with_options(
        &handed,
        CheckOptions { assets: example.assets, targets: example.targets, ..CheckOptions::default() },
        example.root,
    )
    .map_err(|refused| format!("refused: {}", refused.text(&handed)))?;
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.map_err(|refused| format!("refused: {}", refused.text(&handed)))?;
    Ok(warnings)
}

/// What is wrong with each of `kinds`, a table of warnings: each row
/// earned by its own programs, and no id shared.
fn table_problems(kinds: &[Kind]) -> Vec<String> {
    let mut problems = Vec::new();
    let refusal_ids: BTreeSet<&str> = refusals::kinds().map(|kind| kind.id).collect();
    let mut ids = BTreeSet::new();
    for kind in kinds {
        let Kind { id, rule, fix, warned: example, quiet } = kind;
        let mut fail = |what: String| problems.push(format!("{id}: {what}"));
        if !ids.insert(*id) {
            fail("another kind of warning has this id".to_string());
        }
        if refusal_ids.contains(id) {
            fail("a kind of refusal has this id".to_string());
        }
        if rule.trim().is_empty() || fix.trim().is_empty() {
            fail("its rule or its fix is empty".to_string());
        }
        let files = example.files;
        if files.is_empty() || quiet.is_empty() || files.iter().chain(quiet.iter()).any(|File { path, text }| path.is_empty() || text.trim().is_empty()) {
            fail("a program with no files, or a file with no path or no text".to_string());
        }
        if files == *quiet {
            fail("its warned program and its quiet program are the same".to_string());
        }
        match warned(quiet, example) {
            Ok(warnings) if warnings.is_empty() => {}
            Ok(warnings) => fail(format!("its quiet program gets warnings: {}", warnings.text(&handed(quiet)))),
            Err(refused) => fail(format!("its quiet program is {refused}")),
        }
        let warnings = match warned(files, example) {
            Ok(warnings) => warnings,
            Err(refused) => {
                fail(format!("its warned program is {refused}"));
                continue;
            }
        };
        let at = marked(files, &example.at);
        let warning = match (warnings.warnings.as_slice(), warnings.more) {
            ([one], 0) if one.id == *id && Some(one.at) == at && one.file == example.at.file => one,
            _ => {
                fail(format!("its warned program is to get one warning at {at:?}, and gets: {}", warnings.text(&handed(files))));
                continue;
            }
        };
        if let Some(edit) = &warning.write {
            let edited: Vec<(&str, String)> = files
                .iter()
                .map(|File { path, text }| (*path, if path.strip_suffix(".pr").unwrap_or(path) == warning.file { support::with_edit(text, edit) } else { text.to_string() }))
                .collect();
            let quiet: Vec<(&str, String)> = quiet.iter().map(|File { path, text }| (*path, text.to_string())).collect();
            if edited != quiet {
                fail(format!("its warning's edit gives {edited:?}, not its quiet program"));
            }
        }
    }
    problems
}

/// Every kind of warning is earned by its own row, and no id is shared.
#[test]
fn each_kind_of_warning_is_earned_by_its_own_row() {
    let problems = table_problems(warnings::ALL);
    eprintln!("{} kinds of warning", warnings::ALL.len());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A row in no table, whose warned program no finder warns about, and
/// whose id is a refusal's: the checks above say both.
#[test]
fn a_row_no_finder_earns_is_found_out() {
    const MAIN: &str = "component App\n  state plan = \"monthly\"\n";
    const QUIET: &str = "component App\n  state plan = \"monthly\"  persist\n";
    let row = Kind {
        id: "foreign.semicolon",
        rule: "A rule.",
        fix: "A fix.",
        warned: Example { files: &[File { path: "main.pr", text: MAIN }], root: "main", at: Mark { file: "main", text: "plan", nth: 0 }, assets: &[], targets: &[] },
        quiet: &[File { path: "main.pr", text: QUIET }],
    };
    let problems = table_problems(&[row, row]);
    assert!(problems.iter().any(|problem| problem.contains("another kind of warning has this id")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("a kind of refusal has this id")), "{problems:?}");
    assert!(problems.iter().any(|problem| problem.contains("is to get one warning")), "{problems:?}");
    assert!(warnings::kind_of(row.id).is_none());
}

/// The opening of the `transferable` programs below: `Plans` as a cover,
/// `Checkout` over it with `move`, and `Done` over that with `move`, each
/// page's view written after it by the test.
const CARRY_SHOP: &str = "\
routes nav
  plans \"/\"
  checkout \"/checkout\"
  done \"/done\"

event client opened()

component Shop
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action next
    nav = push(nav, path(\"checkout\"))

  action finish
    nav = push(nav, path(\"done\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(go=next)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(go=finish)  presentation=\"custom\"
      if e.name == \"done\"
        Done  presentation=\"custom\"

component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`
";

/// [`CARRY_SHOP`] with the three pages' views `plans`, `checkout` and
/// `done`, each page holding a state `shown` its view may read, and what
/// compiling it as `nux check` does warns about.
fn carry_warnings(plans: &str, checkout: &str, done: &str, more: &str) -> Warnings {
    let page = |name: &str, props: bool, view: &str| {
        let props = if props { "  props\n    go: action\n\n" } else { "" };
        format!("\ncomponent {name}\n{props}  state shown = true\n\n  view\n    column\n{view}")
    };
    let source = format!("{CARRY_SHOP}{}{}{}{more}", page("Plans", true, plans), page("Checkout", true, checkout), page("Done", false, done));
    let handed = [("main.pr", source.as_str())];
    let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    warnings
}

/// The warnings of a component whose view is `view`, a `column` beside a
/// `button` that ends the Experience, compiled as `nux check` compiles it.
fn drawing_warnings(view: &str) -> Warnings {
    let source = format!(
        "routes nav\n  done \"/\"\n\nevent client finished()\n\ncomponent Finished\n  on finished\n    show\n\n  action show\n    nav = push(nav, path(\"done\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Done(close=close)\n\ncomponent Done\n  props\n    close: action\n\n  view\n    column\n{view}      button press=close\n        text \"Close\"\n"
    );
    let handed = [("main.pr", source.as_str())];
    let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    warnings
}

/// [`drawing_warnings`] with `view` inside an initially-hidden `if` arm, so a
/// drawing with thousands of command-made SVG shapes still fits a route's
/// startup admission share (`MAX_VIEW_STEPS / MAX_PRESENTED`) while exercising
/// `svg.group_opacity` over the full drawing.
fn drawing_warnings_in_arm(view: &str) -> Warnings {
    let source = format!(
        "routes nav\n  done \"/\"\n\nevent client finished()\n\ncomponent Finished\n  on finished\n    show\n\n  action show\n    nav = push(nav, path(\"done\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Done(close=close)\n\ncomponent Done\n  props\n    close: action\n  state shown = false\n\n  view\n    column\n      if shown\n{view}      button press=close\n        text \"Close\"\n"
    );
    let handed = [("main.pr", source.as_str())];
    let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    warnings
}

/// `svg.group_opacity` is given where a part's `opacity` fades shapes
/// that overlap each on its own, and nowhere else: on a `g` whose shapes
/// overlap, naming the one beneath first, by its `id` or by its tag and
/// line; on a shape with both a fill and a stroke, and on a `g` above
/// one; and not on a `g` whose
/// shapes stand apart, a shape with a fill alone, or an opacity of 1. A
/// part beneath that writes its own `fill-opacity`, or one above that
/// passes one down, takes the warning with no edit, since the fade
/// cannot then be written in its paints.
///
/// Oracle: SVG's stroke geometry: a miter join of half-width w at a
/// corner of angle a reaches w / sin(a / 2) from it, which a miter limit
/// of 4 holds to 4w; the chevron's corner is about 53 degrees, so its
/// point reaches about 2.24 half-widths, 11.2. SVG's group opacity, which composites the group's content and
/// fades it once (Compositing and Blending, group opacity), against the
/// engine's node opacity, which fades each shape beneath the node; two
/// squares 0 to 10 and 5 to 15 share the square 5 to 10, and two 0 to 4
/// and 10 to 14 share nothing.
#[test]
fn a_fade_is_warned_where_shapes_it_fades_overlap() {
    let svg = "      svg viewBox=\"0 0 24 24\" width=24\n";
    let ids = |warnings: &Warnings| warnings.warnings.iter().map(|warning| (warning.id, warning.at.start.line, warning.message.clone(), warning.write.is_some())).collect::<Vec<_>>();
    let overlap = drawing_warnings(&format!("{svg}        g opacity=0.5\n          rect id=\"back\" width=10 height=10\n          rect x=5 y=5 width=10 height=10\n"));
    assert_eq!(
        ids(&overlap),
        [("svg.group_opacity", 27, "`opacity` on this `g` fades `back` and the `rect` on line 29 each on its own, and they overlap, so `back` shows through the `rect` on line 29".to_owned(), true)]
    );
    let painted = drawing_warnings(&format!("{svg}        circle cx=12 cy=12 r=10 fill=#16a34a stroke=#14532d opacity=\"50%\"\n"));
    assert_eq!(
        ids(&painted),
        [("svg.group_opacity", 27, "`opacity` on this `circle` fades its fill and its stroke each on its own, so the fill shows through the stroke".to_owned(), true)]
    );
    let own = drawing_warnings(&format!("{svg}        g opacity=0.5\n          rect width=10 height=10 fill-opacity=0.8\n          rect x=5 y=5 width=10 height=10\n"));
    assert_eq!(ids(&own).iter().map(|(id, _, _, edit)| (*id, *edit)).collect::<Vec<_>>(), [("svg.group_opacity", false)], "no edit where a part writes its own");
    let beneath = drawing_warnings(&format!("{svg}        g opacity=0.5\n          circle id=\"dot\" cx=12 cy=12 r=10 fill=#16a34a stroke=#14532d\n"));
    assert_eq!(
        ids(&beneath),
        [("svg.group_opacity", 27, "`opacity` on this `g` fades the fill and the stroke of `dot` each on its own, so the fill shows through the stroke".to_owned(), true)]
    );
    // A miter join reaches past half the stroke's width: the point of
    // this chevron, 10 wide, reaches about 11.2 above its line's corner
    // at 10, 0, over the small square at 8, -10 to 12, -8.
    let mitered = drawing_warnings("      svg viewBox=\"-20 -20 60 60\" width=60\n        g opacity=0.5\n          path id=\"chevron\" d=\"M0 20 L10 0 L20 20\" fill=\"none\" stroke=#000000 stroke-width=10\n          rect id=\"tip\" x=8 y=-10 width=4 height=2\n");
    assert_eq!(ids(&mitered).iter().map(|(id, _, _, _)| *id).collect::<Vec<_>>(), ["svg.group_opacity"], "a miter's point is in the box");
    let above = drawing_warnings("      svg viewBox=\"0 0 24 24\" width=24 fill-opacity=0.2\n        circle cx=12 cy=12 r=10 fill=#16a34a stroke=#14532d opacity=0.5\n");
    assert_eq!(ids(&above).iter().map(|(id, _, _, edit)| (*id, *edit)).collect::<Vec<_>>(), [("svg.group_opacity", false)], "no edit where the svg passes one down");
    for quiet in [
        "        g opacity=0.5\n          rect width=4 height=4\n          rect x=10 y=10 width=4 height=4\n",
        "        circle cx=12 cy=12 r=10 fill=#16a34a opacity=0.5\n",
        "        g opacity=1\n          rect width=10 height=10\n          rect x=5 y=5 width=10 height=10\n",
    ] {
        assert!(drawing_warnings(&format!("{svg}{quiet}")).is_empty(), "{quiet}");
    }
}

/// A faded `g` over so many shapes that the work runs out before its
/// overlap is found is warned all the same, naming its first two shapes
/// and claiming no overlap of theirs: 8000 rects one apart, the last on
/// the one before it, so the only overlap is the last pair compared.
///
/// Oracle: the rule that the warning never misses a fade that shows
/// (UNIV-7784, D); the work budget, 64 units a byte and 2^20 more, here
/// near 21 million for some 330,000 bytes, against the 32 million pairs
/// of 8000 boxes; and the approved sentence for this case (item 14).
#[test]
fn a_fade_over_more_shapes_than_the_work_compares_is_warned_all_the_same() {
    let count = 8000;
    let mut view = String::from("        svg viewBox=\"0 0 16000 1\" width=24\n          g opacity=0.5\n");
    for at in 0..count {
        let x = if at + 1 == count { 2 * (at - 1) } else { 2 * at };
        view.push_str(&format!("            rect x={x} width=1 height=1\n"));
    }
    let warnings = drawing_warnings_in_arm(&view);
    let found: Vec<_> = warnings.warnings.iter().map(|warning| (warning.id, warning.at.start.line, warning.message.clone())).collect();
    assert_eq!(
        found,
        [(
            "svg.group_opacity",
            29,
            "`opacity` on this `g` fades each of its shapes on its own, the `rect` on line 30 and the `rect` on line 31 among them: where two overlap, the one beneath shows through".to_owned()
        )]
    );
}

/// A faded `g` too large to compare leaves the work for the faded `g`
/// after it: the first, 8000 rects apart, is warned with the sentence
/// that claims no overlap, without comparing them; the second, two rects
/// that overlap, is compared and warned with the sentence that names
/// them.
///
/// Oracle: as above, the 32 million pairs of the first past its near 21
/// million units; the second's one pair, 0 to 10 and 5 to 15 sharing 5
/// to 10.
#[test]
fn a_faded_group_too_large_to_compare_leaves_the_work_for_the_next() {
    let count = 8000;
    let mut view = String::from("        svg viewBox=\"0 0 16000 20\" width=24\n          g opacity=0.5\n");
    for at in 0..count {
        view.push_str(&format!("            rect x={} width=1 height=1\n", 2 * at));
    }
    view.push_str("          g opacity=0.5\n            rect id=\"back\" y=5 width=10 height=10\n            rect id=\"front\" x=5 y=10 width=10 height=10\n");
    let warnings = drawing_warnings_in_arm(&view);
    let found: Vec<_> = warnings.warnings.iter().map(|warning| (warning.id, warning.at.start.line, warning.message.clone())).collect();
    assert_eq!(
        found,
        [
            (
                "svg.group_opacity",
                29,
                "`opacity` on this `g` fades each of its shapes on its own, the `rect` on line 30 and the `rect` on line 31 among them: where two overlap, the one beneath shows through".to_owned()
            ),
            ("svg.group_opacity", 29 + 1 + count, "`opacity` on this `g` fades `back` and `front` each on its own, and they overlap, so `back` shows through `front`".to_owned()),
        ]
    );
}

/// `move.transfer_breaks` is silent for a `transferable` component some
/// step carries, though the step after it pairs it with a `row`; for one
/// whose uses are inside an `if`, which no pair reads; and for one used
/// only inside a carried component, which travels inside it.
///
/// Oracle: the motion plan's 8b rulings (one warning per component, silent
/// for a marked use inside a carried one or inside an `if`).
#[test]
fn a_transferable_component_some_step_carries_or_no_step_pairs_gets_no_warning() {
    let used = "      Progress shared-element=\"progress\"\n      button press=go\n        text \"Next\"\n";
    let row = "      row shared-element=\"progress\"\n        text \"Done\"\n";
    assert_eq!(carry_warnings(used, used, row, ""), Warnings::default(), "carried from Plans to Checkout");

    let swatch = "      box shared-element=\"swatch\" width=40 height=40 background-color=#1d3a5c\n";
    let inside_if = format!("{swatch}      if shown\n        Progress shared-element=\"progress\"\n      button press=go\n        text \"Next\"\n");
    let plain = format!("{swatch}      text \"Done\"\n");
    assert_eq!(carry_warnings(&inside_if, &inside_if, &plain, ""), Warnings::default(), "no pair reads a use inside an `if`");

    let badge = "\ncomponent Badge transferable\n  view\n    text \"Best value\"\n";
    let with_badge = CARRY_SHOP.replace("    button press=tap\n      text `${taps} taps`\n", "    column\n      button press=tap\n        text `${taps} taps`\n      Badge shared-element=\"badge\"\n");
    assert_ne!(with_badge, CARRY_SHOP);
    let source = format!(
        "{with_badge}\ncomponent Plans\n  props\n    go: action\n\n  view\n    column\n{used}\ncomponent Checkout\n  props\n    go: action\n\n  view\n    column\n{used}\ncomponent Done\n  view\n    column\n{plain}{badge}"
    );
    let handed = [("main.pr", source.as_str())];
    let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    assert_eq!(warnings, Warnings::default(), "Badge travels inside Progress");
}

/// A `transferable` component whose every pair rides an element that
/// flies as two copies is warned once, at its mark, naming that element,
/// with the edit that removes the mark; with the fix's first edit made,
/// that element's `id` removed, it is carried and nothing is warned. One
/// whose pair names something else on the other page is warned naming it,
/// once however many pairs.
///
/// Oracle: the motion plan's 8b rulings (one warning per component; the
/// "other thing" message if any pair has one, else "rides"), and the
/// coordinator's ruled wording of the "rides" fix.
#[test]
fn a_transferable_component_no_step_carries_is_warned_once_with_why() {
    let card = "      column shared-element=\"card\"\n        Progress shared-element=\"progress\"\n      button press=go\n        text \"Next\"\n";
    let done = "      column shared-element=\"card\"\n        Progress shared-element=\"progress\"\n";
    let warnings = carry_warnings(card, card, done, "");
    let [one] = &warnings.warnings[..] else { panic!("{warnings:?}") };
    assert_eq!(one.id, "move.transfer_breaks");
    assert_eq!(
        one.message,
        "`Progress` is `transferable`, but it is inside the element with shared-element \"card\", which flies as two copies, so `Progress` is never carried and flies as two copies with it."
    );
    assert_eq!(
        one.fix,
        "Move the use out of the element with shared-element \"card\", or remove that element's `shared-element`, so `Progress` is carried. If two copies are what you want, remove `transferable` from `Progress`."
    );
    assert_eq!(one.at, span(30, 20, 30, 32), "at the mark");
    assert_eq!(one.write.as_ref().map(|edit| (edit.at, edit.text.as_str())), Some((span(30, 19, 30, 32), "")), "the mark removed");
    let unnamed = |view: &str| view.replace("      column shared-element=\"card\"\n", "      column\n");
    assert_ne!(unnamed(card), card);
    assert_eq!(carry_warnings(&unnamed(card), &unnamed(card), &unnamed(done), ""), Warnings::default(), "the element's `shared-element` removed: carried");

    let used = "      Progress shared-element=\"progress\"\n      button press=go\n        text \"Next\"\n";
    let row = "      row shared-element=\"progress\"\n        text \"Step\"\n";
    let warnings = carry_warnings(used, row, row, "");
    let [one] = &warnings.warnings[..] else { panic!("{warnings:?}") };
    assert_eq!(
        one.message,
        "`Progress` is `transferable`, but it is never carried: in `Checkout`, the shared-element \"progress\" names a `row`, and 1 other page names something else too, so two copies fly.",
        "Done names a `row` too"
    );
    assert_eq!(one.fix, "Use `Progress` with this `shared-element` on both pages, or remove `transferable` from `Progress`.");
}

/// A program with optional styles, component state declarations, and view lines
/// inside a `column`, compiled through emit as `nux check` compiles it.
fn text_program(styles: &str, members: &str, view: &str) -> String {
    format!(
        "{styles}routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n\n  action begin\n    nav = push(nav, path(\"home\"))\n\n  action leave\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n{members}\n  view\n    column\n{view}      button press=close\n        text \"Close\"\n"
    )
}

/// Compiles `source` through emit and returns its warnings.
fn compile_warnings(source: &str) -> Warnings {
    let handed = [("main.pr", source)];
    let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
    written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
    warnings
}

/// The span of the `nth` occurrence of `needle` in `source`.
fn span_of(source: &str, needle: &str, nth: usize) -> Span {
    let (offset, _) = source.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("missing occurrence {nth} of {needle:?}"));
    let past = |start: Pos, text: &str| text.chars().fold(start, |at, c| if c == '\n' { Pos::new(at.line + 1, 1) } else { Pos::new(at.line, at.column + 1) });
    let start = past(Pos::new(1, 1), &source[..offset]);
    Span::new(start, past(start, needle))
}

/// `text.ellipsis_wraps` warns wherever `text-overflow="ellipsis"` sits on
/// text that wraps: no `white-space`, `white-space="normal"`, ellipsis from
/// a style on wrapping text (anchored at `class=`, once per wrapping text),
/// state-chosen `white-space` with no `"nowrap"` branch, height-clipped boxes
/// (UNIV-8128 finding 2), and paragraphs with runs. Where offered, applying
/// the edit removes the warning and still compiles through emit.
///
/// Oracle: CSS Overflow 3 (`text-overflow: ellipsis` applies only to inline
/// overflow on a line that does not wrap, i.e. `white-space: nowrap`) and
/// Levi's D9 "c" decision (2026-12-07).
#[test]
fn ellipsis_on_wrapping_text_is_warned_and_its_edit_quiets_it() {
    // 1. No `white-space`: warned at `text-overflow="ellipsis"`, edit quiets it.
    let no_ws = text_program("", "", "      text \"Long line\" width=120 text-overflow=\"ellipsis\"\n");
    let warnings = compile_warnings(&no_ws);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert!(one.message.contains("white-space=\"nowrap\""), "message: {}", one.message);
    assert_eq!(one.at, span_of(&no_ws, "text-overflow=\"ellipsis\"", 0));
    let edit = one.write.as_ref().expect("inline ellipsis with no white-space offers an edit");
    let edited = support::with_edit(&no_ws, edit);
    assert!(compile_warnings(&edited).is_empty(), "after edit, expected no warnings:\n{edited}");

    // 2. Explicit `white-space="normal"`: warned at `text-overflow="ellipsis"`, no edit.
    let normal_ws = text_program("", "", "      text \"Long line\" width=120 white-space=\"normal\" text-overflow=\"ellipsis\"\n");
    let warnings = compile_warnings(&normal_ws);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert_eq!(one.at, span_of(&normal_ws, "text-overflow=\"ellipsis\"", 0));
    assert!(one.write.is_none(), "no edit when white-space is already written on the text");

    // 3. Ellipsis from a style: warned on each wrapping text at `class=`, with `also` at the style line; non-wrapping text is quiet.
    let styled = text_program(
        "style Truncated\n  text-overflow=\"ellipsis\"\n\n",
        "",
        "      text \"First\" width=120 class=Truncated\n      text \"Second\" width=120 class=Truncated\n      text \"Third\" width=120 class=Truncated white-space=\"nowrap\"\n",
    );
    let warnings = compile_warnings(&styled);
    assert_eq!(warnings.warnings.len(), 2, "expected 2 warnings, got {warnings:?}");
    let style_line = span_of(&styled, "text-overflow=\"ellipsis\"", 0);
    for (nth, warning) in warnings.warnings.iter().enumerate() {
        assert_eq!(warning.id, "text.ellipsis_wraps");
        assert_eq!(warning.at, span_of(&styled, "class=Truncated", nth));
        assert!(warning.write.is_none(), "no edit when ellipsis comes from a style");
        assert_eq!(warning.also.len(), 1, "also points to the style line: {warning:?}");
        assert_eq!(warning.also[0].at, style_line);
    }

    // 4. State-chosen `white-space` with no `"nowrap"` branch: warned, no edit.
    let ternary_normal = text_program(
        "",
        "\n  state compact = false\n",
        "      text \"Long line\" width=120 white-space=(compact ? \"normal\" : \"normal\") text-overflow=\"ellipsis\"\n",
    );
    let warnings = compile_warnings(&ternary_normal);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert!(one.write.is_none(), "no edit when white-space is chosen by expression");

    let derive_normal = text_program(
        "",
        "\n  state compact = false\n  derive ws = compact ? \"normal\" : \"normal\"\n",
        "      text \"Long line\" width=120 white-space=ws text-overflow=\"ellipsis\"\n",
    );
    let warnings = compile_warnings(&derive_normal);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert!(one.write.is_none(), "no edit when white-space comes from a derive expression");

    let match_normal = text_program(
        "",
        "\n  state picked: option<string> = none\n",
        "      text \"Long line\" width=120 white-space=(match picked { case some(_) => \"normal\", case none => \"normal\" }) text-overflow=\"ellipsis\"\n",
    );
    let warnings = compile_warnings(&match_normal);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert!(one.write.is_none(), "no edit when white-space comes from a match expression");

    let class_choice_normal = text_program(
        "style Cut\n  text-overflow=\"ellipsis\"\n\nstyle Normal\n  white-space=\"normal\"\n\n",
        "\n  state compact = false\n",
        "      text \"Long line\" width=120 class=(compact ? Cut : Normal)\n",
    );
    let warnings = compile_warnings(&class_choice_normal);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    assert!(one.write.is_none(), "no edit when ellipsis comes from a class= choice");

    // 5. UNIV-8128 finding 2: wrapping text with ellipsis inside a height-clipped box.
    let height_clipped = text_program(
        "",
        "",
        "      text \"A long sentence that wraps across lines.\" width=90 height=20 line-height=20 overflow=\"hidden\" text-overflow=\"ellipsis\"\n",
    );
    let warnings = compile_warnings(&height_clipped);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    let edit = one.write.as_ref().expect("height-clipped case offers an edit");
    let edited = support::with_edit(&height_clipped, edit);
    assert!(compile_warnings(&edited).is_empty(), "after edit, expected no warnings:\n{edited}");

    // 6. Inline ellipsis overriding a style that sets `white-space="normal"`: edit adds `white-space="nowrap"` on the text.
    let style_normal_inline_ellipsis = text_program(
        "style Body\n  white-space=\"normal\"\n\n",
        "",
        "      text \"Long line\" width=120 class=Body text-overflow=\"ellipsis\"\n",
    );
    let warnings = compile_warnings(&style_normal_inline_ellipsis);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    let edit = one.write.as_ref().expect("inline ellipsis over plain style offers an edit");
    let edited = support::with_edit(&style_normal_inline_ellipsis, edit);
    assert!(compile_warnings(&edited).is_empty(), "after edit, expected no warnings:\n{edited}");

    // 7. Paragraph `text` with runs: warned at `text-overflow="ellipsis"`, edit quiets it.
    let paragraph = text_program(
        "",
        "",
        "      text width=120 text-overflow=\"ellipsis\"\n        text \"Hello \"\n        text \"world\"\n",
    );
    let warnings = compile_warnings(&paragraph);
    let [one] = &warnings.warnings[..] else { panic!("expected 1 warning, got {warnings:?}") };
    assert_eq!(one.id, "text.ellipsis_wraps");
    let edit = one.write.as_ref().expect("paragraph ellipsis offers an edit");
    let edited = support::with_edit(&paragraph, edit);
    assert!(compile_warnings(&edited).is_empty(), "after edit, expected no warnings:\n{edited}");
}

/// `text.ellipsis_wraps` stays quiet when `white-space="nowrap"` holds on at
/// least one branch, when `text-overflow="clip"`, or when `text-overflow` is
/// omitted.
///
/// Oracle: CSS Overflow 3 and Levi's D9 "c" decision (2026-12-07).
#[test]
fn ellipsis_with_nowrap_or_no_ellipsis_is_quiet() {
    let styles = "\
style OneLine
  white-space=\"nowrap\"
  text-overflow=\"ellipsis\"

style Nowrap
  white-space=\"nowrap\"

style Normal
  white-space=\"normal\"

";
    let members = "\n  state compact = false\n  derive ws = compact ? \"nowrap\" : \"normal\"\n  state picked: option<string> = none\n  state raw_ws = \"normal\"\n";
    let view = concat!(
        "      text \"Inline nowrap\" width=120 white-space=\"nowrap\" text-overflow=\"ellipsis\"\n",
        "      text \"Styled nowrap\" width=120 class=OneLine\n",
        "      text \"Ternary nowrap\" width=120 white-space=(compact ? \"nowrap\" : \"normal\") text-overflow=\"ellipsis\"\n",
        "      text \"Derive nowrap\" width=120 white-space=ws text-overflow=\"ellipsis\"\n",
        "      text \"Match nowrap\" width=120 white-space=(match picked { case some(_) => \"nowrap\", case none => \"normal\" }) text-overflow=\"ellipsis\"\n",
        "      text \"Class nowrap\" width=120 class=(compact ? Nowrap : Normal) text-overflow=\"ellipsis\"\n",
        "      text \"Opaque string\" width=120 white-space=raw_ws text-overflow=\"ellipsis\"\n",
        "      text \"Clip only\" width=120 text-overflow=\"clip\"\n",
        "      text \"Plain text\" width=120\n",
        "      text \"Normal only\" width=120 white-space=\"normal\"\n",
    );
    let source = text_program(styles, members, view);
    let warnings = compile_warnings(&source);
    assert_eq!(warnings, Warnings::default(), "expected no warnings, got {warnings:?}");
}

/// D30: keys that only place a box among its neighbors (`margin-top`, etc.)
/// warn when keyed in a `keyframes` block named by `-primer-exit-animation=`,
/// and do not warn for `translate`, `padding-top`, or a block not named by
/// any exit.
#[test]
fn exit_animation_placement_warning_raised_and_quiet() {
    let compile_warnings = |keyframes: &str, attr: &str| {
        let source = format!(
            "\
routes nav
  home \"/\"

event client started()

{keyframes}

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state shown = true
  view
    column
      if shown
        box height=40 background-color=#cc3333 {attr}
      button press=close
        text \"Close\"
"
        );
        let handed = [("main.pr", source.as_str())];
        let program = check_in(&handed, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
        let (written, warnings) = emit_with_warnings(&program, &handed, &HEADER);
        written.unwrap_or_else(|refused| panic!("{}", refused.text(&handed)));
        warnings
    };

    // Raised for `margin-top` in an exit block.
    let warned = compile_warnings(
        "keyframes leave\n  0% margin-top=0 opacity=1\n  100% margin-top=24 opacity=0",
        "-primer-exit-animation=\"leave 300ms ease-in\"",
    );
    let [one] = &warned.warnings[..] else { panic!("expected one warning, got: {warned:?}") };
    assert_eq!(one.id, "exit-animation.placement");
    assert_eq!(one.message, "`margin-top` does nothing on a leaving box; move it with `translate`");

    // Quiet for `translate` in an exit block.
    let quiet_translate = compile_warnings(
        "keyframes leave\n  0% translate=\"0 0\" opacity=1\n  100% translate=\"0 24\" opacity=0",
        "-primer-exit-animation=\"leave 300ms ease-in\"",
    );
    assert_eq!(quiet_translate, Warnings::default(), "translate does not warn");

    // Quiet for a non-placement property (`padding-top`) in an exit block.
    let quiet_padding = compile_warnings(
        "keyframes leave\n  0% padding-top=8 opacity=1\n  100% padding-top=0 opacity=0",
        "-primer-exit-animation=\"leave 300ms ease-in\"",
    );
    assert_eq!(quiet_padding, Warnings::default(), "padding-top does not warn");

    // Quiet when a block keying `margin-top` is NOT named by any `-primer-exit-animation=`.
    let quiet_other = compile_warnings(
        "keyframes nudge\n  0% margin-top=0\n  100% margin-top=12",
        "animation=\"nudge 300ms infinite\"",
    );
    assert_eq!(quiet_other, Warnings::default(), "block not named by any exit does not warn");
}

#[test]
fn media_empty_warning_covers_direct_props_slots_loops_and_guards() {
    let compile = |files: &[(&str, &str)]| {
        let program = check_in(files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let (written, warnings) = emit_with_warnings(&program, files, &HEADER);
        written.unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        warnings
    };

    // 1. Direct `image ""` and `video ""`, prop-passed `Card(photo="")` and
    //    `Player(clip="")` (with `also` pointing to the receiver element),
    //    prop passed through slot children and inline `for` body.
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state items: string[] = [\"a\", \"b\"]
  view
    column
      image \"\" width=40 height=40
      video \"\" width=40 height=40
      Card(photo=\"\")
      Player(clip=\"\")
      Wrapper()
        for item in items key=item
          Card(photo=\"\")
      button press=close
        text \"Close\"

component Wrapper
  slot
  view
    column
      children

component Card
  props
    photo: string
  view
    column
      image photo width=40 height=40

component Player
  props
    clip: string
  view
    column
      video clip width=40 height=40

component UnusedDraft
  view
    column
      image \"\" width=40 height=40
";
    let warned = compile(&[("main.pr", source)]);
    let summaries: Vec<(&str, u32, &str, usize)> = warned
        .warnings
        .iter()
        .map(|w| (w.id, w.at.start.line, w.message.as_str(), w.also.len()))
        .collect();
    assert_eq!(
        summaries,
        vec![
            ("media.empty", 23, "Home has an image with no file.", 0),
            ("media.empty", 24, "Home has a video with no file.", 0),
            ("media.empty", 25, "Home passes no file to Card's image.", 1),
            ("media.empty", 26, "Home passes no file to Player's video.", 1),
            ("media.empty", 29, "Home passes no file to Card's image.", 1),
            ("unused.component", 53, "`UnusedDraft` is never mounted by any reachable route, component, or preview.", 0),
        ],
        "expected direct + prop + slotted-for media.empty warnings, unused.component on UnusedDraft, and NO media.empty warning inside UnusedDraft: {warned:#?}"
    );

    // 2. Properly guarded `if photo != ""` and `else` of `if photo == ""` are quiet,
    //    and mutable `state url = ""` is quiet (not a literal empty placeholder).
    let guarded = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state dynamic_url = \"\"
  view
    column
      image dynamic_url width=40 height=40
      GuardedNeq(photo=\"\")
      GuardedElse(photo=\"\")
      button press=close
        text \"Close\"

component GuardedNeq
  props
    photo: string
  view
    column
      if photo != \"\"
        image photo width=40 height=40

component GuardedElse
  props
    photo: string
  view
    column
      if photo == \"\"
        text \"Placeholder\"
      else
        image photo width=40 height=40
";
    assert_eq!(
        compile(&[("main.pr", guarded)]),
        Warnings::default(),
        "guarded prop checks and mutable state must not emit media.empty"
    );

    // 3. Nested slot isolation and direct-placeholder deduplication:
    //    - `Outer` receives a slotted `image ""` and calls `Inner()` with no children;
    //      `Inner`'s `children` slot must NOT re-walk `Outer`'s slotted children.
    //    - `DirectOnce` has a direct `image ""` and is called twice with different props;
    //      it must warn only once.
    let dedup_and_slots = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      Outer()
        image \"\" width=40 height=40
      DirectOnce(label=\"first\")
      DirectOnce(label=\"second\")
      button press=close
        text \"Close\"

component Outer
  slot
  view
    column
      Inner()
      children

component Inner
  slot
  view
    column
      children

component DirectOnce
  props
    label: string
  view
    column
      text label
      image \"\" width=40 height=40
";
    let dedup_warned = compile(&[("main.pr", dedup_and_slots)]);
    let dedup_summaries: Vec<(&str, u32, &str)> = dedup_warned
        .warnings
        .iter()
        .map(|w| (w.id, w.at.start.line, w.message.as_str()))
        .collect();
    assert_eq!(
        dedup_summaries,
        vec![
            ("media.empty", 23, "Home has an image with no file."),
            ("media.empty", 48, "DirectOnce has an image with no file."),
        ],
        "expected each direct placeholder once without slot leakage: {dedup_warned:#?}"
    );

    // 4. Else-if chains, contradicted branches with secondary media/slots,
    //    derive aliases (`derive url = photo`, `derive has_photo = photo != ""`),
    //    aggregated `also` notes for one empty argument used twice, and
    //    preservation past MAX_WARNINGS (20) other warnings.
    let advanced_quiet = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state loading = false
  view
    column
      ElseIfGuarded(loading=loading, photo=\"\")
      ContradictedBranch(photo=\"\", clip=\"\")
        image \"\" width=20 height=20
      DeriveGuarded(photo=\"\")
      BoolDeriveGuarded(photo=\"\")
      button press=close
        text \"Close\"

component ElseIfGuarded
  props
    loading: boolean
    photo: string
  view
    column
      if loading
        text \"Loading\"
      else if photo != \"\"
        image photo width=40 height=40
      else
        text \"Empty\"

component ContradictedBranch
  props
    photo: string
    clip: string
  slot
  view
    column
      if photo != \"\"
        column
          video clip width=40 height=40
          children

component DeriveGuarded
  props
    photo: string
  derive url = photo
  view
    column
      if url != \"\"
        image url width=40 height=40

component BoolDeriveGuarded
  props
    photo: string
  derive has_photo = photo != \"\"
  view
    column
      if has_photo
        image photo width=40 height=40
";
    assert_eq!(
        compile(&[("main.pr", advanced_quiet)]),
        Warnings::default(),
        "else-if chains, contradicted branches, and derive guards must be quiet"
    );

    let shared_and_overflow = format!(
        "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
{}      SharedReceiver(media=\"\")
      image \"\" width=40 height=40
      button press=close
        text \"Close\"

component SharedReceiver
  props
    media: string
  view
    column
      image media width=40 height=40
      video media width=40 height=40
",
        "      text \"Clip\" text-overflow=\"ellipsis\"\n".repeat(20)
    );
    let overflow_warned = compile(&[("main.pr", shared_and_overflow.as_str())]);
    let media_warnings: Vec<_> = overflow_warned
        .warnings
        .iter()
        .filter(|w| w.id == "media.empty")
        .collect();
    assert_eq!(
        media_warnings.len(),
        2,
        "both media.empty warnings must survive 20 text.ellipsis_wraps warnings: {overflow_warned:#?}"
    );
    let shared = media_warnings
        .iter()
        .find(|w| w.message.contains("SharedReceiver"))
        .expect("SharedReceiver warning");
    assert_eq!(
        shared.also.len(),
        2,
        "shared empty argument must aggregate notes for both image and video: {shared:#?}"
    );
}

#[test]
fn fake_system_ui_warnings_catch_mock_os_surfaces_without_false_positives() {
    let compile = |body: &str| -> Warnings {
        let src = format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n  view\n    column\n{body}\n"
        );
        let files = [("main.pr", src.as_str())];
        let program = check_in(&files, &[], &[], "main")
            .unwrap_or_else(|refused| panic!("refused:\n{}", refused.text(&files)));
        let (written, warnings) = emit_with_warnings(&program, &files, &HEADER);
        written.unwrap_or_else(|refused| panic!("emit refused:\n{}", refused.text(&files)));
        warnings
    };

    // 1. Fake permission alerts (iOS & Android copy, plus Don't Allow + Allow + context).
    for (label, body) in [
        ("ios_tracking", "      text \"Ask App Not to Track\"\n      button press=close\n        text \"Allow\""),
        ("android_notif", "      text \"Allow Demo to send you notifications?\"\n      button press=close\n        text \"Allow\""),
        ("dont_allow_pair", "      text \"Camera access\"\n      button press=close\n        text \"Don't Allow\"\n      button press=close\n        text \"Allow\""),
    ] {
        let w = compile(body);
        assert!(
            w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
            "{label} should trigger system.fake_permission_alert, got {w:#?}"
        );
    }

    // 2. Fake OS sheets (HealthKit, StoreKit, Google Play, OAuth, Review).
    for (label, body) in [
        ("healthkit", "      text \"Apple Health\"\n      button press=close\n        text \"Turn On All\"\n      button press=close\n        text \"Allow\""),
        ("healthkit_access", "      text \"Health Access\"\n      button press=close\n        text \"Turn On All\""),
        ("storekit", "      text \"Double Click to Pay\"\n      button press=close\n        text \"Close\""),
        ("google_play", "      text \"Google Play\"\n      button press=close\n        text \"1-tap buy\""),
        ("oauth", "      text \"\\\"Demo\\\" Wants to Use \\\"google.com\\\" to Sign In\"\n      button press=close\n        text \"Continue\""),
        ("review", "      text \"Enjoying Demo? Tap a star to rate it on the App Store.\"\n      button press=close\n        text \"Submit\""),
    ] {
        let w = compile(body);
        assert!(
            w.warnings.iter().any(|item| item.id == "system.fake_os_sheet"),
            "{label} should trigger system.fake_os_sheet, got {w:#?}"
        );
    }

    // 3. Fake keyboards (telephone keypad + From Messages OTP bar + for-loop QWERTY rows).
    for (label, body) in [
        ("phone_pad", "      text \"ABC\"\n      text \"DEF\"\n      text \"GHI\"\n      text \"JKL\"\n      button press=close\n        text \"Close\""),
        ("otp_bar", "      text \"From Messages\"\n      text \"482 910\"\n      button press=close\n        text \"Close\""),
        ("for_qwerty", "      for k in [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\"] key=k\n        button press=close\n          text k"),
    ] {
        let w = compile(body);
        assert!(
            w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
            "{label} should trigger system.fake_keyboard, got {w:#?}"
        );
    }

    // 4. Genuine app UI must emit zero fake-OS warnings (including former false-positive traps).
    for (label, body) in [
        ("paywall", "      text \"Unlock Pro\"\n      text \"Cancel anytime\"\n      button press=close\n        text \"Subscribe\""),
        ("health_explainer", "      text \"Sync with Apple Health\"\n      text \"Track your daily steps and sleep automatically.\"\n      button press=close\n        text \"Connect Health\""),
        ("notif_explainer", "      text \"Stay consistent with daily reminders\"\n      button press=close\n        text \"Turn on notifications\"\n      button press=close\n        text \"Maybe later\""),
        ("ready_to_record", "      text \"Ready to record audio?\"\n      button press=close\n        text \"Enable microphone\""),
        ("ready_to_record_tap_allow", "      text \"Ready to record audio? Tap Allow.\"\n      button press=close\n        text \"Enable microphone\""),
        ("we_would_like_notif", "      text \"We would like to send you notifications about your order.\"\n      button press=close\n        text \"Turn on notifications\""),
        ("double_click_later", "      text \"Double-click to pay later.\"\n      button press=close\n        text \"Continue\""),
        ("no_one_wants_password", "      text \"No one wants to use a password to sign in.\"\n      button press=close\n        text \"Continue\""),
        ("promotions_word_boundary", "      text \"Promotions\"\n      button press=close\n        text \"Don't Allow\"\n      button press=close\n        text \"Allow\""),
        ("from_messages_headline", "      text \"From Messages to Memories\"\n      button press=close\n        text \"Continue\""),
        ("pay_instructions", "      text \"On the next screen, double-click to pay with Apple Pay.\"\n      button press=close\n        text \"Continue\""),
        ("alphabet_index", "      for ch in [\"A\", \"B\", \"C\", \"D\", \"E\", \"F\", \"G\", \"H\", \"I\", \"J\", \"K\", \"L\", \"M\", \"N\", \"O\", \"P\", \"Q\", \"R\", \"S\", \"T\", \"U\", \"V\", \"W\", \"X\", \"Y\", \"Z\"] key=ch\n        text ch"),
        ("choice_pills", "      text \"A\"\n      text \"B\"\n      text \"C\"\n      button press=close\n        text \"Continue\""),
    ] {
        let w = compile(body);
        assert!(w.is_empty(), "{label} should emit zero warnings, got {w:#?}");
    }

    // 5. Mutually exclusive branches (if/else) must not combine into a false positive.
    let exclusive_src = "\
routes nav
  home \"/\"
event client started()
component App
  state ok = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    ok = not ok
  view
    for e in stack(nav) key=e.id
      Home(ok=ok, toggle=toggle)
component Home
  props
    ok: boolean
    toggle: action
  view
    column
      text \"Notifications\"
      button press=toggle
        text (ok ? \"Allow\" : \"Don't Allow\")
";
    let exclusive_files = [("main.pr", exclusive_src)];
    let exclusive_prog = check_in(&exclusive_files, &[], &[], "main").unwrap();
    let (res, exclusive_w) = emit_with_warnings(&exclusive_prog, &exclusive_files, &HEADER);
    res.unwrap();
    assert!(exclusive_w.is_empty(), "mutually exclusive Allow / Don't Allow must stay quiet: {exclusive_w:#?}");

    // 6. Component prop fills carrying fake alert text are detected.
    let prop_alert_src = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      Title(copy=\"Allow Demo to send you notifications?\")
      button press=close
        text \"Allow\"
component Title
  props
    copy: string
  view
    text copy
";
    let prop_files = [("main.pr", prop_alert_src)];
    let prop_prog = check_in(&prop_files, &[], &[], "main").unwrap();
    let (res, prop_w) = emit_with_warnings(&prop_prog, &prop_files, &HEADER);
    res.unwrap();
    assert!(
        prop_w.warnings.iter().any(|w| w.id == "system.fake_permission_alert"),
        "prop-passed fake permission alert must be detected: {prop_w:#?}"
    );

    // 7. Complementary sibling `if ok` / `if not ok` must not combine into a false positive.
    let sibling_guards_src = "\
routes nav
  home \"/\"
event client started()
component App
  state ok = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    ok = not ok
  view
    for e in stack(nav) key=e.id
      Home(ok=ok, toggle=toggle)
component Home
  props
    ok: boolean
    toggle: action
  view
    column
      text \"Camera access\"
      if ok
        button press=toggle
          text \"Allow\"
      if not ok
        button press=toggle
          text \"Don't Allow\"
";
    let sg_files = [("main.pr", sibling_guards_src)];
    let sg_prog = check_in(&sg_files, &[], &[], "main").unwrap();
    let (res, sg_w) = emit_with_warnings(&sg_prog, &sg_files, &HEADER);
    res.unwrap();
    assert!(sg_w.is_empty(), "sibling `if ok` / `if not ok` must stay quiet: {sg_w:#?}");

    // 8. Static callee warning is reported once (not duplicated per caller).
    let dedup_src = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      Inner(who=\"Demo\", close=close)
      Inner(who=\"Other\", close=close)
component Inner
  props
    who: string
    close: action
  view
    column
      text who
      button press=close
        text \"Ask App Not to Track\"
";
    let dedup_files = [("main.pr", dedup_src)];
    let dedup_prog = check_in(&dedup_files, &[], &[], "main").unwrap();
    let (res, dedup_w) = emit_with_warnings(&dedup_prog, &dedup_files, &HEADER);
    res.unwrap();
    let perm_count = dedup_w.warnings.iter().filter(|w| w.id == "system.fake_permission_alert").count();
    assert_eq!(perm_count, 1, "static callee fake alert must not duplicate per caller: {dedup_w:#?}");

    // 9. iOS HealthKit wording rendered by Play ("Would Like to Access Your Health Data" + "Turn On All").
    let hk_wording_src = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      text \"“Demo” Would Like to Access Your Health Data\"
      text \"Turn On All\"
      button press=close
        text \"Don't Allow\"
      button press=close
        text \"Allow\"
";
    let hk_files = [("main.pr", hk_wording_src)];
    let hk_prog = check_in(&hk_files, &[], &[], "main").unwrap();
    let (res, hk_w) = emit_with_warnings(&hk_prog, &hk_files, &HEADER);
    res.unwrap();
    assert!(
        hk_w.warnings.iter().any(|w| w.id == "system.fake_os_sheet"),
        "HealthKit 'Would Like to Access Your Health Data' sheet must trigger system.fake_os_sheet: {hk_w:#?}"
    );
}

#[test]
fn fake_keyboard_detects_derived_lists_indexed_keys_and_button_labels_without_false_positives() {
    let compile = |src: &str| -> Warnings {
        let files = [("main.pr", src)];
        let program = check_in(&files, &[], &[], "main")
            .unwrap_or_else(|refused| panic!("refused:\n{}", refused.text(&files)));
        let (written, warnings) = emit_with_warnings(&program, &files, &HEADER);
        written.unwrap_or_else(|refused| panic!("emit refused:\n{}", refused.text(&files)));
        warnings
    };

    // 1. `for` over component-local `derive` constant list rows (including shift ternary).
    let derived_for = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state shift = false
  derive row1 = shift ? [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"O\", \"P\"] : [\"q\", \"w\", \"e\", \"r\", \"t\", \"y\", \"u\", \"i\", \"o\", \"p\"]
  derive row2 = [\"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\", \"K\", \"L\"]
  action flip
    shift = not shift
  view
    column
      row
        for k in row1 key=k
          button press=close
            text k
      row
        for k in row2 key=k
          button press=close
            text k
      button press=flip
        text \"Shift\"
";
    let w = compile(derived_for);
    let kb_count = w.warnings.iter().filter(|item| item.id == "system.fake_keyboard").count();
    assert_eq!(kb_count, 1, "derived list `for` QWERTY rows must emit 1 system.fake_keyboard warning: {w:#?}");

    // 2. Top-level `derive` (`Read::Fact`) passed through a component prop into `for`.
    let fact_prop_for = "\
derive ROW1 = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"O\", \"P\"]
derive ROW2 = [\"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\", \"K\", \"L\"]
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      KeyRow(keys=ROW1, tap=close)
      KeyRow(keys=ROW2, tap=close)
component KeyRow
  props
    keys: string[]
    tap: action
  view
    row
      for k in keys key=k
        button press=tap
          text k
";
    let w = compile(fact_prop_for);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "top-level derive + prop-forwarded list `for` must trigger system.fake_keyboard: {w:#?}"
    );

    // 3. Derived list of shape records + nested `for` over row shapes.
    let shape_records_for = "\
shape KeyRow
  id: string
  keys: string[]
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive rows = [
    KeyRow(id=\"r1\", keys=[\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"O\", \"P\"]),
    KeyRow(id=\"r2\", keys=[\"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\", \"K\", \"L\"])
  ]
  view
    column
      for r in rows key=r.id
        row
          for k in r.keys key=k
            button press=close
              text k
";
    let w = compile(shape_records_for);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "shape-record nested `for` keyboard must trigger system.fake_keyboard: {w:#?}"
    );

    // 4. Real `wax-time-capsule`-style keyboard: helper `fn entry(values, index)` using
    //    `match values.at(index)`, multi-mode `keymap` ternary (`digits` / `symbols` / `letters`),
    //    slotted `CompositionPad`, `LetterKey` with `KeyPreview`, plus hidden `<input>`.
    let wax_style = "\
fn entry(values: string[], index: number): string = match values.at(index) { case some(v) => v, case none => \"\" }
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Studio(close=leave)
component Studio
  props
    close: action
  state typed = \"\"
  state shift = false
  state keypad = 0
  state stage = 1
  state pulse = false
  state preview = \"\"
  derive digits = [\"1\", \"2\", \"3\", \"4\", \"5\", \"6\", \"7\", \"8\", \"9\", \"0\", \"-\", \"/\", \":\", \";\", \"(\", \")\", \"$\", \"&\", \"@\", \".\", \",\", \"?\", \"!\", \"'\", \"+\", \"=\"]
  derive symbols = [\"<\", \">\", \":\", \")\", \"(\", \"=\", \"^\", \"*\", \"~\", \"/\", \"[\", \"]\", \"{\", \"}\", \"#\", \"%\", \"&\", \"+\", \"|\", \"-\", \"_\", \".\", \"?\", \"!\", \",\", \"'\"]
  derive keymap = keypad == 1 ? digits : (keypad == 2 ? symbols : letters)
  derive letters = shift ? [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"O\", \"P\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\", \"K\", \"L\", \"Z\", \"X\", \"C\", \"V\", \"B\", \"N\", \"M\"] : [\"q\", \"w\", \"e\", \"r\", \"t\", \"y\", \"u\", \"i\", \"o\", \"p\", \"a\", \"s\", \"d\", \"f\", \"g\", \"h\", \"j\", \"k\", \"l\", \"z\", \"x\", \"c\", \"v\", \"b\", \"n\", \"m\"]
  derive key_q = entry(keymap, 0)
  derive key_w = entry(keymap, 1)
  derive key_e = entry(keymap, 2)
  derive key_r = entry(keymap, 3)
  derive key_t = entry(keymap, 4)
  derive key_y = entry(keymap, 5)
  derive key_u = entry(keymap, 6)
  derive key_i = entry(keymap, 7)
  derive key_o = entry(keymap, 8)
  derive key_p = entry(keymap, 9)
  derive key_a = entry(keymap, 10)
  derive key_s = entry(keymap, 11)
  derive key_d = entry(keymap, 12)
  derive key_f = entry(keymap, 13)
  derive key_g = entry(keymap, 14)
  derive key_h = entry(keymap, 15)
  derive key_j = entry(keymap, 16)
  action rename(v: string)
    typed = v
  action keypress(ch: string)
    typed = `${typed}${ch}`
    preview = ch
    pulse = not pulse
  action toggle_mode
    shift = not shift
    keypad = keypad == 0 ? 1 : (keypad == 1 ? 2 : 0)
  action next_stage
    stage = stage == 1 ? 2 : 1
  view
    column
      if stage == 1
        input id=\"question\" value=typed change=rename label=\"Question\" autofocus=true return-key=\"done\"
      if stage == 1
        CompositionPad()
          row
            button id=\"key_q\" label=key_q press=keypress(key_q)
              LetterKey(glyph=key_q, raised=(preview == key_q), pulse=pulse)
            button id=\"key_w\" label=key_w press=keypress(key_w)
              LetterKey(glyph=key_w, raised=(preview == key_w), pulse=pulse)
            button id=\"key_e\" label=key_e press=keypress(key_e)
              LetterKey(glyph=key_e, raised=(preview == key_e), pulse=pulse)
            button id=\"key_r\" label=key_r press=keypress(key_r)
              LetterKey(glyph=key_r, raised=(preview == key_r), pulse=pulse)
            button id=\"key_t\" label=key_t press=keypress(key_t)
              LetterKey(glyph=key_t, raised=(preview == key_t), pulse=pulse)
            button id=\"key_y\" label=key_y press=keypress(key_y)
              LetterKey(glyph=key_y, raised=(preview == key_y), pulse=pulse)
            button id=\"key_u\" label=key_u press=keypress(key_u)
              LetterKey(glyph=key_u, raised=(preview == key_u), pulse=pulse)
            button id=\"key_i\" label=key_i press=keypress(key_i)
              LetterKey(glyph=key_i, raised=(preview == key_i), pulse=pulse)
            button id=\"key_o\" label=key_o press=keypress(key_o)
              LetterKey(glyph=key_o, raised=(preview == key_o), pulse=pulse)
            button id=\"key_p\" label=key_p press=keypress(key_p)
              LetterKey(glyph=key_p, raised=(preview == key_p), pulse=pulse)
          row
            button id=\"key_a\" label=key_a press=keypress(key_a)
              LetterKey(glyph=key_a, raised=(preview == key_a), pulse=pulse)
            button id=\"key_s\" label=key_s press=keypress(key_s)
              LetterKey(glyph=key_s, raised=(preview == key_s), pulse=pulse)
            button id=\"key_d\" label=key_d press=keypress(key_d)
              LetterKey(glyph=key_d, raised=(preview == key_d), pulse=pulse)
            button id=\"key_f\" label=key_f press=keypress(key_f)
              LetterKey(glyph=key_f, raised=(preview == key_f), pulse=pulse)
            button id=\"key_g\" label=key_g press=keypress(key_g)
              LetterKey(glyph=key_g, raised=(preview == key_g), pulse=pulse)
            button id=\"key_h\" label=key_h press=keypress(key_h)
              LetterKey(glyph=key_h, raised=(preview == key_h), pulse=pulse)
            button id=\"key_j\" label=key_j press=keypress(key_j)
              LetterKey(glyph=key_j, raised=(preview == key_j), pulse=pulse)
          button press=toggle_mode
            text \"123\"
      button press=next_stage
        text \"Next\"
      button press=close
        text \"Close\"
component CompositionPad
  slot
  view
    column
      children
component LetterKey
  props
    glyph: string
    raised: boolean
    pulse: boolean
  view
    stack
      text glyph
      if raised and pulse
        KeyPreview(glyph=glyph)
      if raised and not pulse
        KeyPreview(glyph=glyph)
component KeyPreview
  props
    glyph: string
  view
    box
      text glyph
";
    let w = compile(wax_style);
    let kb_warnings: Vec<_> = w.warnings.iter().filter(|item| item.id == "system.fake_keyboard").collect();
    assert_eq!(
        kb_warnings.len(),
        1,
        "wax-time-capsule pattern must emit exactly 1 system.fake_keyboard warning: {w:#?}"
    );

    // 5. Button `label=` key labels with no `text` children (icon/custom keycaps)
    //    and accessible telephone keypad button labels (`"2 ABC"`, `"3 DEF"`, ...).
    let button_label_qwerty = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive keys = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\"]
  view
    column
      for k in keys key=k
        button label=`Key ${k}` press=close
          box width=32 height=40
";
    let w = compile(button_label_qwerty);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "button label-only QWERTY keys must trigger system.fake_keyboard: {w:#?}"
    );

    let button_label_phone = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      button label=\"2 ABC\" press=close
        box width=44 height=44
      button label=\"3 DEF\" press=close
        box width=44 height=44
      button label=\"4 GHI\" press=close
        box width=44 height=44
      button label=\"5 JKL\" press=close
        box width=44 height=44
";
    let w = compile(button_label_phone);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "button label-only iOS telephone keypad must trigger system.fake_keyboard: {w:#?}"
    );

    // 6. Button `id="key_<c>"` fallback when both children and `label=` are unresolved.
    let button_id_qwerty = "\
routes nav
  home \"/\"
event client started()
component App
  state caption = \"key\"
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    caption = \"done\"
    exit
  view
    for e in stack(nav) key=e.id
      Home(caption=caption, close=leave)
component Home
  props
    caption: string
    close: action
  view
    column
      button id=\"key_q\" label=caption press=close
        box width=32 height=40
      button id=\"key_w\" label=caption press=close
        box width=32 height=40
      button id=\"key_e\" label=caption press=close
        box width=32 height=40
      button id=\"key_r\" label=caption press=close
        box width=32 height=40
      button id=\"key_t\" label=caption press=close
        box width=32 height=40
      button id=\"key_y\" label=caption press=close
        box width=32 height=40
      button id=\"key_u\" label=caption press=close
        box width=32 height=40
      button id=\"key_i\" label=caption press=close
        box width=32 height=40
      button id=\"key_a\" label=caption press=close
        box width=32 height=40
      button id=\"key_s\" label=caption press=close
        box width=32 height=40
      button id=\"key_d\" label=caption press=close
        box width=32 height=40
      button id=\"key_f\" label=caption press=close
        box width=32 height=40
      button id=\"key_g\" label=caption press=close
        box width=32 height=40
      button id=\"key_h\" label=caption press=close
        box width=32 height=40
      button id=\"key_j\" label=caption press=close
        box width=32 height=40
";
    let w = compile(button_id_qwerty);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "button id `key_<c>` QWERTY fallback must trigger system.fake_keyboard: {w:#?}"
    );

    // 7. Inline `match keys.at(idx)` + `derive` list + per-key `if / else if / else`.
    let indexed_match_and_elseif = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state mode = 0
  derive keys = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\"]
  action cycle
    mode = mode == 0 ? 1 : (mode == 1 ? 2 : 0)
  view
    column
      for item, idx in keys key=item
        if mode == 1
          button press=close
            text \"1\"
        else if mode == 2
          button press=close
            text \"!\"
        else
          button press=close
            text (match keys.at(idx) { case some(v) => v, case none => \"\" })
      button press=cycle
        text \"Mode\"
";
    let w = compile(indexed_match_and_elseif);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "inline `match keys.at(idx)` + derive list + per-key `if/else if/else` must trigger system.fake_keyboard: {w:#?}"
    );

    // 8. Negative tests: legitimate non-keyboard `derive` lists, numeric/calculator keypads,
    //    avatar chips, unused derives, real `<input>` forms, and normal form button labels
    //    must all produce 0 warnings.
    let legitimate_non_keyboards = [
        (
            "derived_alphabet_index",
            "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive alpha = [\"A\", \"B\", \"C\", \"D\", \"E\", \"F\", \"G\", \"H\", \"I\", \"J\", \"K\", \"L\", \"M\", \"N\", \"O\", \"P\", \"Q\", \"R\", \"S\", \"T\", \"U\", \"V\", \"W\", \"X\", \"Y\", \"Z\"]
  view
    column
      for ch in alpha key=ch
        button label=ch press=close
          text ch
",
        ),
        (
            "derived_numeric_pin_and_calculator",
            "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive pad = [\"7\", \"8\", \"9\", \"/\", \"4\", \"5\", \"6\", \"*\", \"1\", \"2\", \"3\", \"-\", \"0\", \".\", \"=\", \"+\"]
  view
    column
      for sym in pad key=sym
        button label=sym press=close
          text sym
",
        ),
        (
            "derived_avatar_initial_chips",
            "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive initials = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\"]
  view
    row
      for ch in initials key=ch
        button press=close
          text ch
",
        ),
        (
            "unused_qwerty_derive_and_real_input_form",
            "\
routes nav
  home \"/\"
event client started()
component App
  state name = \"\"
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action edit(v: string)
    name = v
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(name=name, edit=edit, close=leave)
component Home
  props
    name: string
    edit: action(string)
    close: action
  derive unused_qwerty = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"O\", \"P\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\"]
  view
    column padding-bottom=\"env(bottom-inset)\"
      input id=\"name\" label=\"Your name\" value=name change=edit autofocus=true return-key=\"done\"
      button id=\"photo0\" label=\"Photo 1\" press=close
        box width=44 height=44
      button id=\"submit\" label=\"Submit\" press=close
        text \"Continue\"
",
        ),
        (
            "button_labels_do_not_trigger_permission_alert_or_os_sheet",
            "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      text \"Camera access settings\"
      button label=\"Don't Allow\" press=close
        box width=44 height=44
      button label=\"Allow\" press=close
        box width=44 height=44
",
        ),
        (
            "half_resolved_guarded_ternary_preserves_mutual_exclusion",
            "\
routes nav
  home \"/\"
event client started()
component App
  state ok = true
  state dynamic_cta = \"Skip\"
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    ok = not ok
    dynamic_cta = \"Later\"
  view
    for e in stack(nav) key=e.id
      Home(ok=ok, dynamic_cta=dynamic_cta, toggle=toggle)
component Home
  props
    ok: boolean
    dynamic_cta: string
    toggle: action
  view
    column
      text \"Camera access\"
      button press=toggle
        text (ok ? dynamic_cta : \"Allow\")
      if ok
        button press=toggle
          text \"Don't Allow\"
",
        ),
    ];

    for (label, src) in legitimate_non_keyboards {
        let w = compile(src);
        assert!(w.is_empty(), "{label} must emit zero warnings, got {w:#?}");
    }

    // 9. Codex P2 regressions:
    // 9a. Unresolved forwarded prop condition (`ok=(mode < 2)`) must keep sibling
    //     `if ok` / `if not ok` branches mutually exclusive inside the callee.
    let forwarded_unresolved_prop = "\
routes nav
  home \"/\"
event client started()
component App
  state mode = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action bump
    mode = mode + 1
  view
    for e in stack(nav) key=e.id
      Home(ok=(mode < 2), bump=bump)
component Home
  props
    ok: boolean
    bump: action
  view
    column
      text \"Camera access\"
      if ok
        button press=bump
          text \"Allow\"
      if not ok
        button press=bump
          text \"Don't Allow\"
";
    assert!(
        compile(forwarded_unresolved_prop).is_empty(),
        "unresolved forwarded prop condition must preserve callee mutual exclusion"
    );

    // 9b. Independent mounted instances of the same component must NOT treat each
    //     other's local state equality guards as mutually exclusive.
    let two_panel_instances = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      PadPanel(start=1, close=close)
      PadPanel(start=2, close=close)
component PadPanel
  props
    start: number
    close: action
  state mode = start
  action flip
    mode = mode == 1 ? 2 : 1
  view
    column
      if mode == 1
        column
          text \"ABC\"
          text \"DEF\"
      if mode == 2
        column
          text \"GHI\"
          text \"JKL\"
      button press=flip
        text \"Switch\"
      button press=close
        text \"Close\"
";
    let w = compile(two_panel_instances);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "two sibling mounted instances with distinct local state guards must combine: {w:#?}"
    );

    // 9c. Enclosing view guard must suppress standalone hits from contradictory
    //     derived branches (`derive msg = active ? \"Safe\" : \"Ask App Not to Track\"`).
    let guarded_standalone_hit = "\
routes nav
  home \"/\"
event client started()
component App
  state active = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action flip
    active = not active
  view
    for e in stack(nav) key=e.id
      Home(active=active, flip=flip)
component Home
  props
    active: boolean
    flip: action
  derive msg = active ? \"Safe\" : \"Ask App Not to Track\"
  view
    column
      if active
        text msg
      button press=flip
        text \"Continue\"
";
    assert!(
        compile(guarded_standalone_hit).is_empty(),
        "unreachable derived standalone hit under enclosing view guard must stay quiet"
    );

    // 9d. Per-iteration loop condition (`if idx < 1`) must prune false iterations.
    let loop_idx_guard = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for label, idx in labels key=label
        if idx < 1
          text label
      button press=close
        text \"Close\"
";
    assert!(
        compile(loop_idx_guard).is_empty(),
        "loop `if idx < 1` only shows ABC and must not trigger telephone keypad warning"
    );

    // 9e. View-level `match keys.at(idx)` must skip the unreachable `none` arm.
    let view_match_reachable = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive keys = [\"Q\", \"W\", \"E\", \"R\", \"T\", \"Y\", \"U\", \"I\", \"A\", \"S\", \"D\", \"F\", \"G\", \"H\", \"J\"]
  view
    column
      for k, idx in keys key=k
        match keys.at(idx)
          case some(v)
            text \"ok\"
          case none
            button press=close
              text k
      button press=close
        text \"Close\"
";
    assert!(
        compile(view_match_reachable).is_empty(),
        "unreachable `case none` in view `match keys.at(idx)` must not trigger fake_keyboard"
    );

    // 9f. Numeric template interpolation (`${k}${idx}` stays quiet; numeric OTP warns).
    let numeric_template_quiet = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for k, idx in labels key=k
        text `${k}${idx}`
      button press=close
        text \"Close\"
";
    assert!(
        compile(numeric_template_quiet).is_empty(),
        "template `${{k}}${{idx}}` renders ABC0..JKL3 and must not trigger telephone keypad warning"
    );

    let numeric_template_otp = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive code = 482910
  view
    column
      text \"From Messages\"
      text `${code}`
      button press=close
        text \"Close\"
";
    let w = compile(numeric_template_otp);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "numeric OTP code interpolated in template must trigger system.fake_keyboard: {w:#?}"
    );

    // 10. Codex Round 2 regressions:
    // 10a. Chained derived conditions (40 levels deep) must respect MAX_EXPR_DEPTH
    //      without overflowing the stack.
    let mut chained_derives = String::from(
        "routes nav\n  home \"/\"\nevent client started()\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\ncomponent Home\n  props\n    close: action\n  state v0 = 1\n",
    );
    for i in 1..=40 {
        chained_derives.push_str(&format!(
            "  derive v{i} = v{} > 0 ? 1 : 0\n",
            i - 1
        ));
    }
    chained_derives.push_str(
        "  action bump\n    v0 = v0 + 1\n  view\n    column\n      if v40 > 0\n        text \"Safe\"\n      button press=bump\n        text \"Bump\"\n      button press=close\n        text \"Close\"\n",
    );
    assert!(
        compile(&chained_derives).is_empty(),
        "40 chained derived conditions must terminate cleanly without stack overflow"
    );

    // 10b. Binary comparisons with an unresolved branch must not fold to a constant.
    let binary_unknown_branch = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state active = true
  state mode = 1
  action flip
    active = not active
    mode = mode == 1 ? 2 : 1
  view
    column
      if (active ? mode : 0) == 1
        text \"Ask App Not to Track\"
      button press=flip
        text \"Allow\"
      button press=close
        text \"Close\"
";
    let w = compile(binary_unknown_branch);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "unresolved branch in `(active ? mode : 0) == 1` must not suppress visible alert: {w:#?}"
    );

    // 10c. Forwarded per-iteration loop condition `RowWidget(ok=(idx < 1))` must fold.
    let forwarded_loop_cond = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for label, idx in labels key=label
        RowWidget(ok=(idx < 1), caption=label)
      button press=close
        text \"Close\"
component RowWidget
  props
    ok: boolean
    caption: string
  view
    column
      if ok
        text caption
";
    assert!(
        compile(forwarded_loop_cond).is_empty(),
        "forwarded `ok=(idx < 1)` only renders ABC and must not trigger telephone keypad warning"
    );

    // 10d. Match with unresolved subject + unresolved `some` arm must not fold `==`
    //      using only the `none` arm.
    let match_unresolved_some_arm = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state idx = 0
  derive labels = [\"B\"]
  derive picked = match labels.at(idx) { case some(v) => v, case none => \"A\" }
  action bump
    idx = idx + 1
  view
    column
      if picked == \"B\"
        text \"Ask App Not to Track\"
      button press=bump
        text \"Allow\"
      button press=close
        text \"Close\"
";
    let w = compile(match_unresolved_some_arm);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "match with unresolved `some` arm must not fold `picked == \"B\"` to false: {w:#?}"
    );

    // 10e. Partially resolved template must not fold `==` against an exact string.
    let partial_template_eq = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state mode = 1
  derive tag = `mode:${mode}`
  action bump
    mode = mode + 1
  view
    column
      if tag == \"mode:1\"
        text \"Ask App Not to Track\"
      button press=bump
        text \"Allow\"
      button press=close
        text \"Close\"
";
    let w = compile(partial_template_eq);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "partially resolved template must not fold `tag == \"mode:1\"` to false: {w:#?}"
    );

    // 10f. Literal list beyond 128 items (up to plan's row limit) must still be inspected.
    let mut long_items: Vec<String> = (0..128).map(|i| format!("\"item{i}\"")).collect();
    long_items.extend(["\"ABC\"", "\"DEF\"", "\"GHI\"", "\"JKL\""].into_iter().map(str::to_string));
    let long_list_src = format!(
        "routes nav\n  home \"/\"\nevent client started()\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\ncomponent Home\n  props\n    close: action\n  view\n    column\n      for label in [{}] key=label\n        text label\n      button press=close\n        text \"Close\"\n",
        long_items.join(", ")
    );
    let w = compile(&long_list_src);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "literal list items beyond 128 must still be inspected: {w:#?}"
    );

    // 10g. Nested approximate template preserves interpolated static suffix text.
    let nested_approx_template = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state user = \"Alex\"
  derive inner = `${user} 482 910`
  derive banner = `From Messages ${inner}`
  action rename
    user = \"Sam\"
  view
    column
      text banner
      button press=rename
        text \"Rename\"
      button press=close
        text \"Close\"
";
    let w = compile(nested_approx_template);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "nested approximate template must preserve interpolated OTP suffix: {w:#?}"
    );

    // 10h. Unwritten `state` initialized from a reactive prop retains its mount-time
    //      value under live prop guards, while repeated reads never cross-combine.
    let state_mount_vs_live_guard = "\
routes nav
  home \"/\"
event client started()
component App
  state active = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    active = not active
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(active=active, start=(active ? 1 : 2), toggle=toggle, close=leave)
component Home
  props
    active: boolean
    start: number
    toggle: action
    close: action
  state saved = start
  view
    column
      if not active
        column
          if saved == 1
            text \"Ask App Not to Track\"
      button press=toggle
        text \"Toggle\"
      button press=close
        text \"Allow\"
";
    let w = compile(state_mount_vs_live_guard);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "mount-time state initialized from reactive prop must stay reachable under live `if not active`: {w:#?}"
    );

    let state_mount_repeated_reads = "\
routes nav
  home \"/\"
event client started()
component App
  state active = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    active = not active
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(start=(active ? \"Allow\" : \"Don't Allow\"), toggle=toggle, close=leave)
component Home
  props
    start: string
    toggle: action
    close: action
  state saved = start
  view
    column
      text \"Notifications\"
      button press=toggle
        text saved
      button press=close
        text saved
";
    assert!(
        compile(state_mount_repeated_reads).is_empty(),
        "repeated reads of a branched mount-time state must stay mutually exclusive"
    );

    // 10i. In-bounds indexing of unresolved non-optional list items is known `some`
    //      (dead `case none` is skipped), while optional-element lists can still hit `case none`.
    let in_bounds_non_opt_list = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state name = \"Alex\"
  derive names = [name, name, name, name]
  derive fallback = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  action rename
    name = \"Sam\"
  view
    column
      for label, idx in fallback key=label
        text (match names.at(idx) { case some(v) => v, case none => label })
      button press=rename
        text \"Rename\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(in_bounds_non_opt_list).is_empty(),
        "in-bounds `.at(idx)` over non-optional list items must not visit dead `case none`"
    );

    let in_bounds_opt_list = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state maybe_name: option<string> = none
  derive names = [maybe_name, maybe_name, maybe_name, maybe_name]
  derive fallback = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  action fill
    maybe_name = some(\"Sam\")
  view
    column
      for label, idx in fallback key=label
        text (match names.at(idx) { case some(v) => v, case none => label })
      button press=fill
        text \"Fill\"
      button press=close
        text \"Close\"
";
    let w = compile(in_bounds_opt_list);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "in-bounds `.at(idx)` over optional list elements must still visit reachable `case none`: {w:#?}"
    );

    // 10j. Equality comparisons against `none` fold for resolved options.
    let eq_none_dead_branch = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for label, idx in labels key=label
        if labels.at(idx) == none
          text label
      button press=close
        text \"Close\"
";
    assert!(
        compile(eq_none_dead_branch).is_empty(),
        "`labels.at(idx) == none` is always false for in-bounds indices and must stay quiet"
    );

    // 10k. Reusable component with `key_*` button IDs must not falsely warn during
    //      standalone scanning when every caller fills a resolved non-key `caption`.
    let reusable_key_id_component = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      KeyPad(caption=\"Choice\", tap=close)
component KeyPad
  props
    caption: string
    tap: action
  view
    column
      button id=\"key_q\" label=caption press=tap
        text caption
      button id=\"key_w\" label=caption press=tap
        text caption
      button id=\"key_e\" label=caption press=tap
        text caption
      button id=\"key_r\" label=caption press=tap
        text caption
      button id=\"key_t\" label=caption press=tap
        text caption
      button id=\"key_y\" label=caption press=tap
        text caption
      button id=\"key_u\" label=caption press=tap
        text caption
      button id=\"key_i\" label=caption press=tap
        text caption
      button id=\"key_a\" label=caption press=tap
        text caption
      button id=\"key_s\" label=caption press=tap
        text caption
      button id=\"key_d\" label=caption press=tap
        text caption
      button id=\"key_f\" label=caption press=tap
        text caption
      button id=\"key_g\" label=caption press=tap
        text caption
      button id=\"key_h\" label=caption press=tap
        text caption
      button id=\"key_j\" label=caption press=tap
        text caption
";
    assert!(
        compile(reusable_key_id_component).is_empty(),
        "reusable `key_*` button IDs filled with resolved non-key captions must stay quiet"
    );

    // 10l. Fractional numeric comparisons and division fold accurately.
    let fractional_guard_quiet = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for label, idx in labels key=label
        if idx < 1.5
          text label
      button press=close
        text \"Close\"
";
    assert!(
        compile(fractional_guard_quiet).is_empty(),
        "`idx < 1.5` only renders ABC and DEF and must not trigger telephone keypad warning"
    );

    let fractional_division_template = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive ratio = (1 + 2) / 2
  derive tag = `v${ratio}`
  view
    column
      if tag == \"v1.5\"
        text \"Ask App Not to Track\"
      button press=close
        text \"Allow\"
";
    let w = compile(fractional_division_template);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "fractional division `(1 + 2) / 2` in template + equality must fold accurately: {w:#?}"
    );

    // 10m. Deeply nested view elements across 7 components must not overflow a 2 MiB stack.
    let mut deep_src = String::from(
        "routes nav\n  home \"/\"\nevent client started()\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Layer0(close=leave)\n",
    );
    for layer in 0..7usize {
        deep_src.push_str(&format!(
            "component Layer{layer}\n  props\n    close: action\n  view\n"
        ));
        for depth in 0..22usize {
            let indent = "  ".repeat(depth + 2);
            deep_src.push_str(&format!("{indent}column\n"));
        }
        let leaf_indent = "  ".repeat(24);
        if layer + 1 < 7 {
            deep_src.push_str(&format!("{leaf_indent}Layer{}(close=close)\n", layer + 1));
        } else {
            deep_src.push_str(&format!("{leaf_indent}button press=close\n{leaf_indent}  text \"Done\"\n"));
        }
    }
    let deep_result = std::thread::Builder::new()
        .name("deep-view-warnings".to_string())
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let files = [("main.pr", deep_src.as_str())];
            let program = check_in(&files, &[], &[], "main")
                .unwrap_or_else(|refused| panic!("refused:\n{}", refused.text(&files)));
            let (written, warnings) = emit_with_warnings(&program, &files, &HEADER);
            written.unwrap_or_else(|refused| panic!("emit refused:\n{}", refused.text(&files)));
            warnings
        })
        .expect("spawn 2 MiB stack thread")
        .join()
        .expect("deep view traversal must not overflow 2 MiB stack");
    assert!(
        deep_result.is_empty(),
        "deeply nested non-keyboard view must stay quiet: {deep_result:#?}"
    );

    // 10n. Derived condition preserves its source guard inside the branch.
    let derived_cond_guard = "\
routes nav
  home \"/\"
event client started()
component App
  state active = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    active = not active
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(active=active, toggle=toggle, close=leave)
component Home
  props
    active: boolean
    toggle: action
    close: action
  derive msg = active ? \"Allow\" : \"Don't Allow\"
  view
    column
      text \"Camera access\"
      if msg == \"Allow\"
        text msg
      button press=toggle
        text \"Toggle\"
      button press=close
        text \"Allow\"
";
    assert!(
        compile(derived_cond_guard).is_empty(),
        "branch `if msg == \"Allow\"` must exclude the \"Don't Allow\" variant of `msg`"
    );

    // 10o. Unresolved optional match arms carry complementary presence guards
    //      so repeated reads never combine `some` and `none` branches.
    let unresolved_opt_match_repeated = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state picked: option<string> = none
  derive labels = match picked { case some(_) => [\"ABC\", \"DEF\"], case none => [\"GHI\", \"JKL\"] }
  action select
    picked = some(\"x\")
  view
    column
      for a in labels key=a
        text a
      for b in labels key=b
        text b
      button press=select
        text \"Select\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(unresolved_opt_match_repeated).is_empty(),
        "repeated reads of a match over an optional state must not combine `some` and `none` arms"
    );

    // 10p. Approximate templates with dynamic suffixes must not match exact
    //      telephone sublabels or single-letter keyboard keys.
    let approx_template_no_exact_key = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state count = 1
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  action bump
    count = count + 1
  view
    column
      for k in labels key=k
        text `${k}${count}`
      button press=bump
        text \"Bump\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(approx_template_no_exact_key).is_empty(),
        "approximate template `${{k}}${{count}}` must not match exact telephone keypad sublabels"
    );

    // 10q. Button ID fallback applies per guarded state, so an empty-caption
    //      mode still triggers `system.fake_keyboard` alongside a non-empty mode.
    let per_state_button_id_fallback = "\
routes nav
  home \"/\"
event client started()
component App
  state use_name = false
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    use_name = not use_name
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(use_name=use_name, toggle=toggle, close=leave)
component Home
  props
    use_name: boolean
    toggle: action
    close: action
  view
    column
      KeyPad(caption=(use_name ? \"\" : \"Next\"), tap=close)
      button press=toggle
        text \"Toggle\"
component KeyPad
  props
    caption: string
    tap: action
  view
    column
      button id=\"key_q\" label=caption press=tap
        text caption
      button id=\"key_w\" label=caption press=tap
        text caption
      button id=\"key_e\" label=caption press=tap
        text caption
      button id=\"key_r\" label=caption press=tap
        text caption
      button id=\"key_t\" label=caption press=tap
        text caption
      button id=\"key_y\" label=caption press=tap
        text caption
      button id=\"key_u\" label=caption press=tap
        text caption
      button id=\"key_i\" label=caption press=tap
        text caption
      button id=\"key_a\" label=caption press=tap
        text caption
      button id=\"key_s\" label=caption press=tap
        text caption
      button id=\"key_d\" label=caption press=tap
        text caption
      button id=\"key_f\" label=caption press=tap
        text caption
      button id=\"key_g\" label=caption press=tap
        text caption
      button id=\"key_h\" label=caption press=tap
        text caption
      button id=\"key_j\" label=caption press=tap
        text caption
";
    let w = compile(per_state_button_id_fallback);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "empty-caption branch `use_name ? \"\" : \"Next\"` must still trigger button ID fallback: {w:#?}"
    );

    // 10r. Unmodeled condition inside a component `derive` keeps branch identity
    //      across repeated reads so incompatible arms never combine.
    let unmodeled_derive_cond_repeated = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state count = 0
  derive labels = count < 1 ? [\"ABC\", \"DEF\"] : [\"GHI\", \"JKL\"]
  action bump
    count = count + 1
  view
    column
      for a in labels key=a
        text a
      for b in labels key=b
        text b
      button press=bump
        text \"Bump\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(unmodeled_derive_cond_repeated).is_empty(),
        "repeated reads of `count < 1 ? [ABC, DEF] : [GHI, JKL]` must not combine incompatible arms"
    );

    // 10s. Completed detections rank ahead of higher-scoring incomplete evidence
    //      when truncating beyond `MAX_STATES`.
    let completed_beats_incomplete_cap = "\
routes nav
  home \"/\"
event client started()
component App
  state f1 = true
  state f2 = true
  state f3 = true
  state f4 = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    f1 = not f1
    f2 = not f2
    f3 = not f3
    f4 = not f4
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(f1=f1, f2=f2, f3=f3, f4=f4, toggle=toggle, close=leave)
component Home
  props
    f1: boolean
    f2: boolean
    f3: boolean
    f4: boolean
    toggle: action
    close: action
  view
    column
      if f1
        text \"ABC\"
      else
        row
          text \"A\"
          text \"B\"
          text \"C\"
          text \"D\"
          text \"E\"
      if f2
        text \"DEF\"
      else
        row
          text \"F\"
          text \"G\"
          text \"H\"
          text \"I\"
          text \"J\"
      if f3
        text \"GHI\"
      else
        row
          text \"K\"
          text \"L\"
          text \"M\"
          text \"N\"
          text \"O\"
      if f4
        text \"JKL\"
      else
        row
          text \"P\"
          text \"Q\"
          text \"R\"
          text \"S\"
          text \"T\"
      button press=toggle
        text \"Toggle\"
      button press=close
        text \"Close\"
";
    let w = compile(completed_beats_incomplete_cap);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "completed telephone keypad state must survive MAX_STATES truncation ahead of higher-scoring incomplete letter states: {w:#?}"
    );

    // 10t. Unbound visibility condition inside a button suppresses standalone
    //      `id=` fallback when every caller passes `use_name=true`.
    let unbound_button_cond_no_fp = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      KeyPad(use_name=true, tap=close)
component KeyPad
  props
    use_name: boolean
    tap: action
  view
    column
      button id=\"key_q\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_w\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_e\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_r\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_t\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_y\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_u\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_i\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_a\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_s\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_d\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_f\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_g\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_h\" press=tap
        if use_name
          text \"Next\"
      button id=\"key_j\" press=tap
        if use_name
          text \"Next\"
";
    assert!(
        compile(unbound_button_cond_no_fp).is_empty(),
        "unbound `if use_name` inside `key_*` buttons must not warn when every caller passes `use_name=true`"
    );

    // 10u. Approximate templates do not trigger exact OS sheet or permission copy matches.
    let approx_os_copy_no_fp = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state count = 1
  derive pay_line = `Double Click to Pay ${count}`
  derive track_line = `Ask App Not to Track ${count}`
  action bump
    count = count + 1
  view
    column
      text pay_line
      text track_line
      button press=bump
        text \"Bump\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(approx_os_copy_no_fp).is_empty(),
        "approximate templates with dynamic suffixes must not trigger exact OS sheet or permission copy matches"
    );

    // 10v. Statically resolved blank templates stay exact rather than making
    //      outer templates approximate.
    let exact_blank_template_spacer = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  derive spacer = `${\" \"}`
  derive labels = [\"ABC\", \"DEF\", \"GHI\", \"JKL\"]
  view
    column
      for k in labels key=k
        text `${k}${spacer}`
      button press=close
        text \"Close\"
";
    let w = compile(exact_blank_template_spacer);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "resolved exact blank template spacer must not downgrade outer template to approximate: {w:#?}"
    );

    // 10w. Repeated reads of a helper-function `derive` with an unmodeled comparison
    //      keep call-site branch identity without conflating independent calls.
    let helper_fn_derive_repeated = "\
fn get_labels(count: number): string[] = count < 1 ? [\"ABC\", \"DEF\"] : [\"GHI\", \"JKL\"]
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state count = 0
  derive labels = get_labels(count)
  action bump
    count = count + 1
  view
    column
      for a in labels key=a
        text a
      for b in labels key=b
        text b
      button press=bump
        text \"Bump\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(helper_fn_derive_repeated).is_empty(),
        "repeated reads of `derive labels = get_labels(count)` must not combine incompatible arms"
    );

    // 10x. Completed subtree detection survives when earlier sibling states were
    //      truncated by `MAX_STATES`.
    let orphaned_complete_subtree = "\
routes nav
  home \"/\"
event client started()
component App
  state f1 = true
  state f2 = true
  state f3 = true
  state f4 = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    f1 = not f1
    f2 = not f2
    f3 = not f3
    f4 = not f4
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(f1=f1, f2=f2, f3=f3, f4=f4, toggle=toggle, close=leave)
component Home
  props
    f1: boolean
    f2: boolean
    f3: boolean
    f4: boolean
    toggle: action
    close: action
  view
    column
      if f1
        text \"Welcome\"
      else
        text \"2026\"
      if f2
        text \"A\"
      if f3
        text \"B\"
      if f4
        text \"C\"
      if f1
        column
          text \"ABC\"
          text \"DEF\"
          text \"GHI\"
          text \"JKL\"
      button press=toggle
        text \"Toggle\"
      button press=close
        text \"Close\"
";
    let w = compile(orphaned_complete_subtree);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "completed keypad under `if f1` must not be dropped by earlier MAX_STATES truncation: {w:#?}"
    );

    // 10y. Unbound list condition in a `for` loop inside a button suppresses
    //      standalone `id=` fallback when every caller binds `enabled=true`.
    let unbound_for_list_button_no_fp = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      KeyPad(enabled=true, tap=close)
component KeyPad
  props
    enabled: boolean
    tap: action
  derive captions = enabled ? [\"Choice\"] : []
  view
    column
      button id=\"key_q\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_w\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_e\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_r\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_t\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_y\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_u\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_i\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_a\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_s\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_d\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_f\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_g\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_h\" press=tap
        for cap in captions key=cap
          text cap
      button id=\"key_j\" press=tap
        for cap in captions key=cap
          text cap
";
    assert!(
        compile(unbound_for_list_button_no_fp).is_empty(),
        "unbound list condition inside button `for` must wait for caller binding before ID fallback"
    );

    // 10z. Truncated multi-variant non-empty button labels must not invent
    //      an empty-caption state that triggers `id=` fallback.
    let truncated_non_empty_button_labels = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state color = 0
  derive shade = color == 0 ? \"Red\" : (color == 1 ? \"Blue\" : (color == 2 ? \"Green\" : (color == 3 ? \"Yellow\" : \"Purple\")))
  derive caption = `Choice ${shade}`
  action next_color
    color = color + 1
  view
    column
      button id=\"key_q\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_w\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_e\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_r\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_t\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_y\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_u\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_i\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_a\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_s\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_d\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_f\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_g\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_h\" label=caption press=next_color
        box width=32 height=40
      button id=\"key_j\" label=caption press=next_color
        box width=32 height=40
      button press=close
        text \"Close\"
";
    assert!(
        compile(truncated_non_empty_button_labels).is_empty(),
        "truncated 5-way non-empty template labels must not invent an empty-caption ID fallback"
    );

    // 10aa. Incompatible template joins drop dead prefixes instead of retaining
    //       an exact truncated prefix without its suffix interpolation.
    let incompatible_template_join = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state flag = true
  state a = 0
  state b = 0
  derive head = flag ? (a == 0 ? \"J\" : (a == 1 ? \"J\" : (a == 2 ? \"J\" : \"J\"))) : \"J\"
  derive tail = not flag ? (b == 0 ? \"1\" : (b == 1 ? \"2\" : (b == 2 ? \"3\" : (b == 3 ? \"4\" : (b == 4 ? \"5\" : (b == 5 ? \"6\" : (b == 6 ? \"7\" : \"8\"))))))) : \"9\"
  action flip
    flag = not flag
    a = a + 1
    b = b + 1
  view
    column
      text \"ABC\"
      text \"DEF\"
      text \"GHI\"
      text `${head}KL${tail}`
      button press=flip
        text \"Flip\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(incompatible_template_join).is_empty(),
        "incompatible template interpolation join must not retain exact prefix \"JKL\" without suffix"
    );

    // 10ab. Equality guards resolve computed row values (`item.id`, `idx + 1`)
    //       so per-row mutually exclusive displays never combine.
    let computed_row_eq_guard = "\
shape RowItem
  id: string
  label: string
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state selected = \"r1\"
  state chosen = 1
  derive items = [
    RowItem(id=\"r1\", label=\"ABC\"),
    RowItem(id=\"r2\", label=\"DEF\"),
    RowItem(id=\"r3\", label=\"GHI\"),
    RowItem(id=\"r4\", label=\"JKL\")
  ]
  action pick(id: string)
    selected = id
    chosen = chosen + 1
  view
    column
      for item, idx in items key=item.id
        column
          if selected == item.id
            text item.label
          if chosen == idx + 1
            text item.label
      button press=pick(\"r2\")
        text \"Pick\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(computed_row_eq_guard).is_empty(),
        "computed row equality guards (`selected == item.id`, `chosen == idx + 1`) must keep rows mutually exclusive"
    );

    // 10ac. Boolean literal equality on a derived condition canonicalizes to
    //       the underlying condition guard (`if active == true`).
    let derived_bool_eq_true = "\
routes nav
  home \"/\"
event client started()
component App
  state enabled = true
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action toggle
    enabled = not enabled
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(enabled=enabled, toggle=toggle, close=leave)
component Home
  props
    enabled: boolean
    toggle: action
    close: action
  derive active = not enabled
  derive msg = active ? \"Safe\" : \"Ask App Not to Track\"
  view
    column
      if active == true
        text msg
      button press=toggle
        text \"Toggle\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(derived_bool_eq_true).is_empty(),
        "`if active == true` must exclude the false arm of `derive active = not enabled`"
    );

    // 10ad. Top-level facts (`Read::Fact`) preserve branch identity across
    //       repeated reads of an unmodeled condition.
    let fact_unmodeled_cond_repeated = "\
derive LABELS = here ? [\"ABC\", \"DEF\"] : [\"GHI\", \"JKL\"]
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(labels=LABELS, close=leave)
component Home
  props
    labels: string[]
    close: action
  view
    column
      for a in labels key=a
        text a
      for b in labels key=b
        text b
      button press=close
        text \"Close\"
";
    assert!(
        compile(fact_unmodeled_cond_repeated).is_empty(),
        "repeated reads of a top-level fact with an unmodeled condition must not combine opposite arms"
    );

    // 10ae. Truncated list alternatives (> MAX_EXPR_VARIANTS) still run a
    //       dynamic fallback iteration so omitted loop-body hits are not lost.
    let truncated_nine_list_variants = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state mode = 0
  derive items = mode == 0 ? [\"A\"] : (mode == 1 ? [\"B\"] : (mode == 2 ? [\"C\"] : (mode == 3 ? [\"D\"] : (mode == 4 ? [\"E\"] : (mode == 5 ? [\"F\"] : (mode == 6 ? [\"G\"] : (mode == 7 ? [\"H\"] : [\"Final\"])))))))
  action next
    mode = mode + 1
  view
    column
      for label in items key=label
        if label == \"Final\"
          text \"Ask App Not to Track\"
      button press=next
        text \"Next\"
      button press=close
        text \"Allow\"
";
    let w = compile(truncated_nine_list_variants);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_permission_alert"),
        "omitted 9th list variant beyond MAX_EXPR_VARIANTS must still inspect loop body dynamically: {w:#?}"
    );

    // 10af. Partially resolved OTP code label alongside static `"From Messages"`
    //       still retains its static OTP digit evidence.
    let partial_otp_code_label = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state user = \"Alex\"
  action rename
    user = \"Sam\"
  view
    column
      text \"From Messages\"
      text `${user} 482 910`
      button press=rename
        text \"Rename\"
      button press=close
        text \"Close\"
";
    let w = compile(partial_otp_code_label);
    assert!(
        w.warnings.iter().any(|item| item.id == "system.fake_keyboard"),
        "static OTP digits inside approximate template `${{user}} 482 910` must still pair with \"From Messages\": {w:#?}"
    );

    // 10ag. Pure derive guards inside a resolved `match` binding keep branch
    //       identity across repeated reads.
    let pure_derive_match_binding_repeated = "\
routes nav
  home \"/\"
event client started()
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state count = 0
  derive labels = match some(count) { case some(n) => n < 2 ? [\"ABC\", \"DEF\"] : [\"GHI\", \"JKL\"], case none => [] }
  action bump
    count = count + 1
  view
    column
      for a in labels key=a
        text a
      for b in labels key=b
        text b
      button press=bump
        text \"Bump\"
      button press=close
        text \"Close\"
";
    assert!(
        compile(pure_derive_match_binding_repeated).is_empty(),
        "repeated reads of a pure derive matching `some(count)` must keep branch identity"
    );
}

#[test]
fn target_web_only_warns_only_on_native_only_targets() {
    let src = "\
routes nav
  home \"/\"

event client started()

style TabularLabel
  font-variant-numeric=\"tabular-nums\"

keyframes inset_pulse
  0% box-shadow=\"inset 0 1 2 #00000040\"
  100% box-shadow=\"inset 0 2 4 #00000080\"

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state hovering = false
  action on_hover(active: boolean)
    hovering = active
  action on_key(k: string)
    hovering = k == \"Escape\"
  action on_dbl
    close
  view
    column
      column id=\"tip\" popover=\"auto\" box-shadow=\"inset 0 1 2 #00000040\" animation=\"inset_pulse 200ms\"
        text \"123\" class=TabularLabel
        text \"Normal\" font-variant-numeric=\"normal\"
      button popovertarget=\"tip\" commandfor=\"tip\" command=\"toggle-popover\" hover=on_hover dblclick=on_dbl key=on_key press=close
        text \"Open\"
";
    let files = [("main.pr", src)];

    // 1. Omitted targets (default): zero target.web_only warnings.
    let prog_default = check_with_options(&files, CheckOptions::default(), "main").unwrap();
    let (res, w_default) = emit_with_warnings(&prog_default, &files, &HEADER);
    res.unwrap();
    assert!(
        w_default.warnings.iter().all(|w| w.id != "target.web_only"),
        "omitted targets must not emit target.web_only: {w_default:#?}"
    );

    // 2. Native + web targets: zero target.web_only warnings.
    let prog_mixed = check_with_options(
        &files,
        CheckOptions { targets: &["ios:apple_app_store", "web:web"], ..CheckOptions::default() },
        "main",
    )
    .unwrap();
    let (res, w_mixed) = emit_with_warnings(&prog_mixed, &files, &HEADER);
    res.unwrap();
    assert!(
        w_mixed.warnings.iter().all(|w| w.id != "target.web_only"),
        "targets including web:web must not emit target.web_only: {w_mixed:#?}"
    );

    // 3. Native-only targets: warns on popover, popovertarget, commandfor,
    //    font-variant-numeric (from style, not "normal"), inset box-shadow
    //    (inline + keyframes), dblclick, and key — never on native-supported hover.
    let prog_native = check_with_options(
        &files,
        CheckOptions { targets: &["ios:apple_app_store", "android:google_play"], ..CheckOptions::default() },
        "main",
    )
    .unwrap();
    let (res, w_native) = emit_with_warnings(&prog_native, &files, &HEADER);
    res.unwrap();
    let web_only: Vec<&Warning> = w_native.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert!(web_only.iter().any(|w| w.message.contains("`popover`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`popovertarget`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`commandfor`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`font-variant-numeric`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`box-shadow` with `inset`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`dblclick=`")), "{web_only:#?}");
    assert!(web_only.iter().any(|w| w.message.contains("`key=`")), "{web_only:#?}");
    assert!(
        web_only.iter().all(|w| !w.message.contains("`hover=`")),
        "hover is supported natively and must not warn: {web_only:#?}"
    );
    // Exactly one font-variant-numeric warning (the style line; "normal" is quiet).
    let numeric_count = web_only.iter().filter(|w| w.message.contains("`font-variant-numeric`")).count();
    assert_eq!(numeric_count, 1, "expected exactly 1 font-variant-numeric warning: {web_only:#?}");
}

#[test]
fn target_web_only_respects_disabled_reachability_and_preserves_conditional_class_warnings() {
    // 1. Unreachable :disabled inset shadow on disabled=false produces zero warnings;
    //    disabled=true warns specifically on the :disabled line (line 8), not the base line (line 6).
    let make_disabled_src = |base_shadow: &str, disabled_expr: &str| {
        format!(
            "\
routes nav
  home \"/\"
event client started()
style Card
  box-shadow=\"{base_shadow}\"
  :disabled
    box-shadow=\"inset 0 1 2 #00000040\"
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state blocked = false
  view
    column
      button class=Card disabled={disabled_expr} press=close
        text \"Go\"
"
        )
    };
    let native = CheckOptions { targets: &["ios:apple_app_store"], ..CheckOptions::default() };

    let off_src = make_disabled_src("0 2 6 #00000030", "false");
    let off_files = [("main.pr", off_src.as_str())];
    let off_prog = check_with_options(&off_files, native, "main").unwrap();
    let (res, off_w) = emit_with_warnings(&off_prog, &off_files, &HEADER);
    res.unwrap();
    assert!(
        off_w.warnings.iter().all(|w| w.id != "target.web_only"),
        "disabled=false must not warn on unreachable :disabled inset shadow: {off_w:#?}"
    );

    let on_src = make_disabled_src("0 2 6 #00000030", "true");
    let on_files = [("main.pr", on_src.as_str())];
    let on_prog = check_with_options(&on_files, native, "main").unwrap();
    let (res, on_w) = emit_with_warnings(&on_prog, &on_files, &HEADER);
    res.unwrap();
    let on_web: Vec<&Warning> = on_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(on_web.len(), 1, "disabled=true must warn once: {on_web:#?}");
    assert_eq!(on_web[0].at.start.line, 7, "warning must point at :disabled shadow line (7), not base line (5): {on_web:#?}");

    let dyn_src = make_disabled_src("none", "blocked");
    let dyn_files = [("main.pr", dyn_src.as_str())];
    let dyn_prog = check_with_options(&dyn_files, native, "main").unwrap();
    let (res, dyn_w) = emit_with_warnings(&dyn_prog, &dyn_files, &HEADER);
    res.unwrap();
    let dyn_web: Vec<&Warning> = dyn_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(dyn_web.len(), 1, "dynamic disabled= must warn on reachable :disabled inset shadow: {dyn_web:#?}");
    assert_eq!(dyn_web[0].at.start.line, 7, "warning must point at :disabled shadow line (7): {dyn_web:#?}");

    // 2. Conditional class= with both inset box-shadow and font-variant-numeric reports both features.
    let cond_src = "\
routes nav
  home \"/\"
event client started()
style Rich
  box-shadow=\"inset 0 1 2 #00000040\"
  font-variant-numeric=\"tabular-nums\"
style Plain
  opacity=1
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state rich = true
  view
    column
      text \"42\" class=(rich ? Rich : Plain)
      button press=close
        text \"Close\"
";
    let cond_files = [("main.pr", cond_src)];
    let cond_prog = check_with_options(&cond_files, native, "main").unwrap();
    let (res, cond_w) = emit_with_warnings(&cond_prog, &cond_files, &HEADER);
    res.unwrap();
    let cond_web: Vec<&Warning> = cond_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(cond_web.len(), 1, "conditional class fallback combines distinct features: {cond_web:#?}");
    assert!(cond_web[0].message.contains("`box-shadow` with `inset`"), "{cond_web:#?}");
    assert!(cond_web[0].message.contains("`font-variant-numeric`"), "{cond_web:#?}");

    // 3. Inline harmless attribute overridden by style :disabled inset shadow points to the :disabled style line (7), not the inline box-shadow="none" (24).
    let inline_override_src = "\
routes nav
  home \"/\"
event client started()
style Card
  box-shadow=\"none\"
  :disabled
    box-shadow=\"inset 0 1 2 #00000040\"
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      button class=Card box-shadow=\"none\" disabled=true press=close
        text \"Go\"
";
    let ov_files = [("main.pr", inline_override_src)];
    let ov_prog = check_with_options(&ov_files, native, "main").unwrap();
    let (res, ov_w) = emit_with_warnings(&ov_prog, &ov_files, &HEADER);
    res.unwrap();
    let ov_web: Vec<&Warning> = ov_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(ov_web.len(), 1, "expected 1 warning: {ov_web:#?}");
    assert_eq!(ov_web[0].at.start.line, 7, "warning must point at :disabled style line (7), not inline box-shadow=\"none\": {ov_web:#?}");

    // 4. Literal false conditional class=(false ? Rich : Plain) produces zero warnings.
    let dead_branch_src = "\
routes nav
  home \"/\"
event client started()
style Rich
  box-shadow=\"inset 0 1 2 #00000040\"
  font-variant-numeric=\"tabular-nums\"
style Plain
  box-shadow=\"none\"
  font-variant-numeric=\"normal\"
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  view
    column
      text \"42\" class=(false ? Rich : Plain)
      button press=close
        text \"Close\"
";
    let dead_files = [("main.pr", dead_branch_src)];
    let dead_prog = check_with_options(&dead_files, native, "main").unwrap();
    let (res, dead_w) = emit_with_warnings(&dead_prog, &dead_files, &HEADER);
    res.unwrap();
    assert!(
        dead_w.warnings.iter().all(|w| w.id != "target.web_only"),
        "unreachable literal false class branch must not warn: {dead_w:#?}"
    );

    // 5. `checked=true` + conditional `class=(plain ? Plain : Rich)` + harmless inline `box-shadow="none"`
    //    attributes the warning to `class=`, not the harmless inline attribute.
    let checked_cond_src = "\
routes nav
  home \"/\"
event client started()
style Plain
  opacity=1
style Rich
  :checked
    box-shadow=\"inset 0 1 2 #00000040\"
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state plain = false
  view
    column
      toggle label=\"Enable\" class=(plain ? Plain : Rich) box-shadow=\"none\" checked=true
      button press=close
        text \"Close\"
";
    let cc_files = [("main.pr", checked_cond_src)];
    let cc_prog = check_with_options(&cc_files, native, "main").unwrap();
    let (res, cc_w) = emit_with_warnings(&cc_prog, &cc_files, &HEADER);
    res.unwrap();
    let cc_web: Vec<&Warning> = cc_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(cc_web.len(), 1, "expected 1 warning: {cc_web:#?}");
    assert_eq!(cc_web[0].at.start.line, 25, "{cc_web:#?}");
    assert!(
        checked_cond_src.lines().nth(24).unwrap().get(cc_web[0].at.start.column as usize - 1..cc_web[0].at.end.column as usize - 1)
            .is_some_and(|s| s.starts_with("class=")),
        "expected warning on class=, got: {cc_web:#?}"
    );

    // 6. Inline inset shadow + dynamic `disabled=` + conditional class where one style resets `:disabled`
    //    to `none` and the other has no `:disabled` emits a single deduplicated warning on the inline shadow.
    let inherited_disabled_src = "\
routes nav
  home \"/\"
event client started()
style Plain
  opacity=1
style Rich
  :disabled
    box-shadow=\"none\"
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)
component Home
  props
    close: action
  state plain = true
  state blocked = false
  view
    column
      button class=(plain ? Plain : Rich) box-shadow=\"inset 0 1 2 #00000040\" disabled=blocked press=close
        text \"Go\"
";
    let inh_files = [("main.pr", inherited_disabled_src)];
    let inh_prog = check_with_options(&inh_files, native, "main").unwrap();
    let (res, inh_w) = emit_with_warnings(&inh_prog, &inh_files, &HEADER);
    res.unwrap();
    let inh_web: Vec<&Warning> = inh_w.warnings.iter().filter(|w| w.id == "target.web_only").collect();
    assert_eq!(inh_web.len(), 1, "inherited inline inset shadow must not emit duplicate warning on class=: {inh_web:#?}");
    assert!(
        inherited_disabled_src.lines().nth(25).unwrap().get(inh_web[0].at.start.column as usize - 1..inh_web[0].at.end.column as usize - 1)
            .is_some_and(|s| s.starts_with("box-shadow=")),
        "expected single warning on inline box-shadow=, got: {inh_web:#?}"
    );
}

/// `media.unused_resource` detects declared publish-time `"nuxie/media"` steps
/// that no production-reachable view, shader, canvas, or 3D scene consumes
/// (directly, via runtime expressions, or transitively via `references=`).
#[test]
fn media_unused_resource_detects_unwired_and_tracks_chains_runtime_and_dead_views() {
    let compile = |files: &[(&str, &str)]| {
        let program = check_in(files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let built = primer_compile::emit_for_host(&program, files, &HEADER)
            .unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let warnings = built.warnings.clone();
        (built, warnings)
    };

    // 1. Fully wired direct `picture`, upstream `references=` chain where only
    //    the downstream picture is rendered, and runtime state/action/loop usage
    //    all produce zero warnings and zero `unused_media_resources`.
    let media_pr = r#"use picture, Picture from "nuxie/media"

shape RefUrls
  image_urls: string[]

shape Deck
  card_a: Picture
  card_b: Picture

source server build_chain(): Picture
  let base = picture(model="nano-banana-2", prompt="rough pencil sketch of a lantern")
  let final_shot = picture(model="nano-banana-2/edit", prompt="painted glowing lantern", references=RefUrls(image_urls=[base.address]))
  final_shot

source server build_deck(): Deck
  let a = picture(model="nano-banana-2", prompt="amber glass prism")
  let b = picture(model="nano-banana-2", prompt="cobalt glass prism")
  Deck(card_a=a, card_b=b)
"#;
    let wired_main = r#"use picture from "nuxie/media"
use build_chain, build_deck, Deck from "media"

routes nav
  home "/"

event client started()

component App
  resource hero = picture(model="nano-banana-2", prompt="sunlit alpine ridge")
  resource lantern = build_chain()
  resource deck = build_deck()

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(hero=hero.address, lantern=lantern.address, deck=deck, close=leave)

component Home
  props
    hero: string
    lantern: string
    deck: Deck
    close: action

  state active: string = ""

  action pick(url: string)
    active = url

  view
    column
      image hero width=200 height=120
      image lantern width=200 height=120
      for item in [deck.card_a.address, deck.card_b.address] key=item
        button label="Pick" press=pick(item)
          image item width=80 height=80
      if active != ""
        image active width=120 height=120
      button press=close
        text "Close"
"#;
    let (built_wired, warn_wired) = compile(&[("main.pr", wired_main), ("media.pr", media_pr)]);
    assert_eq!(warn_wired, Warnings::default(), "wired media must emit 0 warnings: {warn_wired:#?}");
    assert!(
        built_wired.unused_media_resources.is_empty(),
        "wired media must have empty unused_media_resources: {:#?}",
        built_wired.unused_media_resources
    );

    // 2. Partial shape usage (`deck.card_a` used, `deck.card_b` unused),
    //    completely unwired direct resource (`orphan`), and a resource used ONLY
    //    by an unreachable dead component (`ghost` in `DeadPreviewOnly`):
    //    all 3 must be reported in `unused_media_resources` and `warnings`.
    let unwired_main = r#"use picture from "nuxie/media"
use build_deck, Deck from "media"

routes nav
  home "/"

event client started()

component App
  resource orphan = picture(model="nano-banana-2", prompt="never rendered banner")
  resource ghost = picture(model="nano-banana-2", prompt="only rendered in dead component")
  resource deck = build_deck()

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(deck=deck, close=leave)

component Home
  props
    deck: Deck
    close: action

  view
    column
      image deck.card_a.address width=120 height=120
      button press=close
        text "Close"

component DeadOnly
  props
    art: string

  view
    image art width=120 height=120
"#;
    let (built_unwired, warn_unwired) = compile(&[("main.pr", unwired_main), ("media.pr", media_pr)]);
    let unused_keys: Vec<(&str, Option<&str>, &str)> = built_unwired
        .unused_media_resources
        .iter()
        .map(|u| (u.resource.as_str(), u.step.as_deref(), u.file.as_str()))
        .collect();
    assert_eq!(
        unused_keys,
        vec![
            ("orphan", None, "main"),
            ("ghost", None, "main"),
            ("deck", Some("b"), "media"),
        ],
        "expected orphan, ghost, and deck.b to be reported unused: {:#?}",
        built_unwired.unused_media_resources
    );
    let media_warnings: Vec<&Warning> = warn_unwired
        .warnings
        .iter()
        .filter(|w| w.id == "media.unused_resource")
        .collect();
    assert_eq!(media_warnings.len(), 3, "expected 3 media.unused_resource warnings: {warn_unwired:#?}");
    // Step inside `source server` (`deck/b` in `media.pr`) points its `also`
    // location to `resource deck = build_deck()` in `main.pr`.
    let deck_warning = media_warnings.iter().find(|w| w.file == "media").expect("media.pr warning");
    assert_eq!(deck_warning.also.len(), 1, "expected `also` pointing to resource decl: {deck_warning:#?}");
    assert_eq!(deck_warning.also[0].file, "main");
}

/// `unused.component` flags dead components and separates live vs dead inline
/// SVG counts/bytes without ever flagging large reachable SVGs or legitimately
/// reachable/exported/preview/recording components.
#[test]
fn unused_component_detects_dead_components_and_tracks_live_vs_dead_svg_metrics() {
    let compile = |files: &[(&str, &str)]| {
        let program = check_in(files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let built = primer_compile::emit_for_host(&program, files, &HEADER)
            .unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        let warnings = built.warnings.clone();
        (built, warnings)
    };

    let exported_pr = r#"export component PublicWidget
  view
    text "Exported widget"

component InternalDeadSvg
  view
    svg width=64 height=64 viewBox="0 0 64 64"
      path d="M4 32 L60 32" stroke=#ffffff stroke-width=2 fill="none"
"#;
    let plain_pr = r#"component ReExportedWidget
  view
    text "Re-exported widget"
"#;
    let reexport_pr = r#"export use ReExportedWidget from "plain"
"#;
    let main_pr = r#"use PublicWidget from "exported"
use ReExportedWidget from "reexport"

routes nav
  home "/"
  detail "/detail"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action open_detail
    nav = push(nav, path("detail"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail, close=leave)
      if e.name == "detail"
        Detail(close=leave)

component Home
  props
    go: action
    close: action

  state expanded = false
  state rows: string[] = ["one", "two"]

  view
    column
      LiveCalligraphy()
      SlotFrame()
        SlottedChild()
      if expanded
        BranchChild()
      for r in rows key=r
        RowItem(label=r)
      button press=go
        text "Detail"
      button press=close
        text "Close"

component Detail
  props
    close: action

  view
    column
      button press=close
        text "Done"

component LiveCalligraphy
  view
    svg width=240 height=120 viewBox="0 0 240 120"
      path d="M10 80 C40 10, 65 10, 95 80 S150 150, 180 80" stroke=#f5e6d3 stroke-width=3 fill="none"
      path d="M20 96 C60 40, 120 40, 220 96" stroke=#f5e6d3 stroke-width=2 fill="none"

component SlotFrame
  slot
  view
    column
      children

component SlottedChild
  view
    text "In slot"

component BranchChild
  view
    text "In branch"

component RowItem
  props
    label: string
  view
    text label

component PreviewOnlyCard
  view
    text "Shown by preview"

component LegacyFallbackSvg
  view
    svg width=80 height=80 viewBox="0 0 80 80"
      circle cx=40 cy=40 r=32 fill=#334455

component DeadPlainHelper
  view
    text "Unreferenced"

preview "Card Preview"
  PreviewOnlyCard()
"#;

    let (built, warnings) = compile(&[
        ("main.pr", main_pr),
        ("exported.pr", exported_pr),
        ("plain.pr", plain_pr),
        ("reexport.pr", reexport_pr),
    ]);

    // Only `InternalDeadSvg`, `LegacyFallbackSvg`, and `DeadPlainHelper` are dead.
    // `LiveCalligraphy`, `SlotFrame`, `SlottedChild`, `BranchChild`, `RowItem`,
    // `Detail`, `PreviewOnlyCard`, `PublicWidget`, and `ReExportedWidget` must ALL be quiet!
    let dead_names: Vec<(&str, &str, usize, bool)> = built
        .unused_components
        .iter()
        .map(|c| (c.file.as_str(), c.name.as_str(), c.svg_count, c.svg_bytes > 0))
        .collect();
    assert_eq!(
        dead_names,
        vec![
            ("exported", "InternalDeadSvg", 1, true),
            ("main", "LegacyFallbackSvg", 1, true),
            ("main", "DeadPlainHelper", 0, false),
        ],
        "unexpected unused_components: {:#?}",
        built.unused_components
    );

    let unused_warnings: Vec<(&str, &str)> = warnings
        .warnings
        .iter()
        .filter(|w| w.id == "unused.component")
        .map(|w| (w.file.as_str(), w.message.as_str()))
        .collect();
    assert_eq!(unused_warnings.len(), 3, "expected 3 unused.component warnings: {warnings:#?}");

    // Live vs dead SVG metrics must cleanly separate `LiveCalligraphy` from the two dead SVG components.
    assert_eq!(built.svg_metrics.live_count, 1, "{:?}", built.svg_metrics);
    assert!(built.svg_metrics.live_bytes > 100, "live SVG bytes should cover LiveCalligraphy: {:?}", built.svg_metrics);
    assert_eq!(built.svg_metrics.dead_count, 2, "{:?}", built.svg_metrics);
    let expected_dead_bytes: usize = built.unused_components.iter().map(|c| c.svg_bytes).sum();
    assert_eq!(built.svg_metrics.dead_bytes, expected_dead_bytes, "{:?}", built.svg_metrics);
    assert!(built.svg_metrics.dead_bytes > 50, "{:?}", built.svg_metrics);
}

/// P1 #1 regression: action props (`Fill::Action` / `Fill::Prop` ->
/// `Press::Prop` / `Step::Prop`), non-tap handlers (`input submit=` / `toggle change=`),
/// and action-to-action parameter + `let` forwarding all propagate media usage
/// into `used_media_steps` with zero false positives.
#[test]
fn media_unused_resource_traces_action_props_handlers_and_action_chains() {
    let source = r#"use picture from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource from_press_prop = picture(model="nano-banana-2", prompt="ocean cliff")
  resource from_step_prop = picture(model="nano-banana-2", prompt="desert dunes")
  resource from_input_submit = picture(model="nano-banana-2", prompt="misty cedar forest")
  resource from_action_chain = picture(model="nano-banana-2", prompt="snowy ridge")
  resource truly_unused = picture(model="nano-banana-2", prompt="forgotten doodle")

  state active: string = ""

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action set_art(url: string)
    let copied = url
    commit_art(copied)

  action commit_art(final_url: string)
    active = final_url

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(active=active, a=from_press_prop.address, b=from_step_prop.address, c=from_input_submit.address, d=from_action_chain.address, pick=set_art, close=leave)

component Home
  props
    active: string
    a: string
    b: string
    c: string
    d: string
    pick: action(string)
    close: action

  state query: string = ""

  action on_query(next: string)
    query = next

  action forward_b
    pick(b)

  action forward_d(url: string)
    let held = url
    relay_d(held)

  action relay_d(x: string)
    pick(x)

  view
    column
      if active != ""
        image active width=160 height=120
      Child(art=a, on_pick=pick)
      button press=forward_b
        text "Pick B"
      input label="Search" value=query change=on_query submit=pick(c)
      button press=forward_d(d)
        text "Pick D"
      button press=close
        text "Close"

component Child
  props
    art: string
    on_pick: action(string)

  view
    button press=on_pick(art)
      text "Pick A"
"#;
    let files = [("main.pr", source)];
    let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let built = primer_compile::emit_for_host(&program, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused: Vec<&str> = built.unused_media_resources.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(unused, vec!["truly_unused"], "only truly_unused should be reported: {:#?}", built.unused_media_resources);
}

/// P1 #2 regression: named function argument reordering (`pick_first(b=unused, a=used)`),
/// multi-call helpers with `match` (`flag ? unwrap_art(a) : unwrap_art(b)`),
/// and nested helper calls (`outer` -> `inner`) all trace accurately.
#[test]
fn media_unused_resource_traces_named_args_multicall_helpers_and_nested_helpers() {
    let source = r#"use picture from "nuxie/media"

fn pick_first(a: string, b: string): string = a

fn unwrap_art(x: option<string>): string =
  match x
    case some(v) => v
    case none => ""

fn inner(y: string): string = y

fn outer(x: string): string = inner(x)

routes nav
  home "/"

event client started()

component App
  resource used_named = picture(model="nano-banana-2", prompt="named arg used")
  resource unused_named = picture(model="nano-banana-2", prompt="named arg ignored")
  resource multi_a = picture(model="nano-banana-2", prompt="first helper call")
  resource multi_b = picture(model="nano-banana-2", prompt="second helper call")
  resource nested_pic = picture(model="nano-banana-2", prompt="nested helper call")

  state flip: boolean = false

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action toggle
    flip = not flip

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(flip=flip, u=used_named.address, n=unused_named.address, a=multi_a.address, b=multi_b.address, k=nested_pic.address, toggle=toggle, close=leave)

component Home
  props
    flip: boolean
    u: string
    n: string
    a: string
    b: string
    k: string
    toggle: action
    close: action

  derive named_out = pick_first(b=n, a=u)
  derive multi_out = flip ? unwrap_art(some(a)) : unwrap_art(some(b))
  derive nested_out = outer(k)

  view
    column
      image named_out width=120 height=120
      image multi_out width=120 height=120
      image nested_out width=120 height=120
      button press=toggle
        text "Toggle"
      button press=close
        text "Close"
"#;
    let files = [("main.pr", source)];
    let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let built = primer_compile::emit_for_host(&program, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused: Vec<&str> = built.unused_media_resources.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(
        unused,
        vec!["unused_named"],
        "only unused_named should be flagged (named args, multi-call match, and nested helpers must trace): {:#?}",
        built.unused_media_resources
    );
}

/// P1 #3 & P3 #8 regression: `send server` parameter flow (`base=style_guide.address`),
/// nested `send server` calls (including publish-time steps inside the callee),
/// and accurate `also` attribution (a `send server` sharing a name with a
/// non-media `resource` must not point `also` at the unrelated `resource`).
#[test]
fn media_unused_resource_traces_send_server_params_nested_sends_and_also_attribution() {
    let sends_pr = r#"use picture, Picture from "nuxie/media"

shape RefUrls
  image_urls: string[]

send server inner_remix(prompt: string, base: string): Picture
  let tpl = picture(model="nano-banana-2", prompt="fixed studio lighting reference")
  let made = picture(model="nano-banana-2/edit", prompt=prompt, references=RefUrls(image_urls=[base, tpl.address]))
  made

send server outer_remix(prompt: string, base: string): Picture
  let out = inner_remix(prompt=prompt, base=base)
  out

send server orphan_send(prompt: string): Picture
  let unused_tpl = picture(model="nano-banana-2", prompt="never referenced send template")
  let made = picture(model="nano-banana-2", prompt=prompt)
  made
"#;
    let main_pr = r#"use picture, Picture from "nuxie/media"
use outer_remix from "sends"

shape Profile
  label: string

source server load_profile(): Profile

routes nav
  home "/"

event client started()

component App
  resource orphan_send = load_profile()
  resource style_guide = picture(model="nano-banana-2", prompt="watercolor reference sheet")
  mutation remixed: Picture

  state note: string = "dawn"

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action run_remix
    send remixed = outer_remix(prompt=note, base=style_guide.address)

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(greeting=orphan_send.label, result=(match remixed { case some(p) => p.address, case none => "" }), remix=run_remix, close=leave)

component Home
  props
    greeting: string
    result: string
    remix: action
    close: action

  view
    column
      text greeting
      if result != ""
        image result width=160 height=120
      button press=remix
        text "Remix"
      button press=close
        text "Close"
"#;
    let files = [("main.pr", main_pr), ("sends.pr", sends_pr)];
    let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let built = primer_compile::emit_for_host(&program, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused: Vec<&str> = built.unused_media_resources.iter().map(|u| u.key.as_str()).collect();
    assert_eq!(
        unused,
        vec!["orphan_send/unused_tpl"],
        "style_guide and inner_remix/tpl must both be marked used; only orphan_send/unused_tpl is unused: {:#?}",
        built.unused_media_resources
    );
    let media_warnings: Vec<&Warning> = built
        .warnings
        .warnings
        .iter()
        .filter(|w| w.id == "media.unused_resource")
        .collect();
    assert_eq!(media_warnings.len(), 1, "{:#?}", built.warnings);
    assert!(
        media_warnings[0].also.is_empty(),
        "send server step must not point `also` at a non-media resource sharing its name: {:#?}",
        media_warnings[0]
    );
}

/// P1 #4 regression: route parameters (`path("detail", routed.address)` ->
/// `e.params.art`) and string `+` concatenation both propagate media usage.
#[test]
fn media_unused_resource_traces_route_params_and_string_concat() {
    let source = r#"use picture from "nuxie/media"

routes nav
  home "/"
  detail "/detail/:art"

event client started()

component App
  resource routed_pic = picture(model="nano-banana-2", prompt="routed hero")
  resource concat_pic = picture(model="nano-banana-2", prompt="concatenated hero")
  resource unused_pic = picture(model="nano-banana-2", prompt="left behind")

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action open_detail
    nav = push(nav, path("detail", routed_pic.address))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(concat_src=`${concat_pic.address}`, go=open_detail, close=leave)
      if e.name == "detail"
        Detail(art=e.params.art, close=leave)

component Home
  props
    concat_src: string
    go: action
    close: action

  view
    column
      image concat_src width=140 height=140
      button press=go
        text "Open Detail"
      button press=close
        text "Close"

component Detail
  props
    art: string
    close: action

  view
    column
      image art width=180 height=180
      button press=close
        text "Close"
"#;
    let files = [("main.pr", source)];
    let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let built = primer_compile::emit_for_host(&program, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused: Vec<&str> = built.unused_media_resources.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(
        unused,
        vec!["unused_pic"],
        "routed_pic and concat_pic must be marked used; only unused_pic is unused: {:#?}",
        built.unused_media_resources
    );
}

/// P2 #5 & #6 regression:
/// 1. Media referenced ONLY via a `preview` block or dead `if false` branch must
///    NOT be marked used in production.
/// 2. An external library `source server` instantiated via the app's `resource`
///    declaration must maintain exact parity between `unused_media_resources`
///    and `media.unused_resource` warnings (anchored at the user's `main.pr`
///    `resource` declaration, not silently dropped from warnings).
#[test]
fn media_unused_resource_preview_dead_branch_and_library_parity() {
    // 1. Preview-only & `if false` dead branch must not mask unused media.
    let preview_dead = r#"use picture from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource preview_only = picture(model="nano-banana-2", prompt="only passed in preview")
  resource dead_branch = picture(model="nano-banana-2", prompt="only passed under if false")

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(dead_url=dead_branch.address, close=leave)

component Home
  props
    dead_url: string
    close: action

  view
    column
      if false
        DeadCard(art=dead_url)
      button press=close
        text "Close"

component DeadCard
  props
    art: string

  view
    image art width=120 height=120

component PreviewCard
  props
    art: string

  view
    image art width=120 height=120

preview "Only Preview"
  PreviewCard(art="")
"#;
    let files = [("main.pr", preview_dead)];
    let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let built = primer_compile::emit_for_host(&program, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused: Vec<&str> = built.unused_media_resources.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(
        unused,
        vec!["preview_only", "dead_branch"],
        "preview-only and dead `if false` media must remain unused: {:#?}",
        built.unused_media_resources
    );

    // 2. Library-file parity: when a `source server` file is marked as an external
    //    library (`is_library() == true`), an app's own root `resource hero = kit_hero()`
    //    must still be reported in BOTH `unused_media_resources` and `warnings`
    //    (anchored at `main`), while a `send server` step inside a library file is
    //    skipped by BOTH `unused_media_resources` and `warnings` (exact parity!).
    let lib_media = r#"use picture, Picture from "nuxie/media"

source server kit_hero(): Picture
  let still = picture(model="nano-banana-2", prompt="external kit hero")
  still

send server lib_send(note: string): Picture
  let lib_tpl = picture(model="nano-banana-2", prompt="library send template")
  let made = picture(model="nano-banana-2", prompt=note)
  made
"#;
    let app_unwired = r#"use kit_hero, lib_send from "kit_media"
use Picture from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource hero = kit_hero()
  mutation sent: Picture
  state note: string = "hi"

  on started
    begin

  action begin
    nav = push(nav, path("home"))

  action trigger_send
    send sent = lib_send(note=note)

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Home(run_send=trigger_send, close=leave)

component Home
  props
    run_send: action
    close: action

  view
    column
      button press=run_send
        text "Send"
      button press=close
        text "Close"
"#;
    let app_files = [("main.pr", app_unwired), ("kit_media.pr", lib_media)];
    let mut lib_prog = check_in(&app_files, &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&app_files)));
    // Mark `kit_media` as an external library file to exercise `SourceFile::is_library()`
    // parity across both root `resource` (`owner_read = Some`) and `send server` (`owner_read = None`).
    let kit_file = lib_prog
        .files
        .iter_mut()
        .find(|f| f.path == "kit_media")
        .expect("kit_media file");
    kit_file.external = true;
    let lib_built = primer_compile::emit_for_host(&lib_prog, &app_files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&app_files)));
    assert_eq!(
        lib_built.unused_media_resources.len(),
        1,
        "root resource `hero` must be reported and library-only `lib_send/lib_tpl` must be skipped: {:#?}",
        lib_built.unused_media_resources
    );
    assert_eq!(lib_built.unused_media_resources[0].file, "main");
    assert_eq!(lib_built.unused_media_resources[0].resource, "hero");
    let lib_warnings: Vec<&Warning> = lib_built
        .warnings
        .warnings
        .iter()
        .filter(|w| w.id == "media.unused_resource")
        .collect();
    assert_eq!(
        lib_warnings.len(),
        lib_built.unused_media_resources.len(),
        "unused_media_resources and media.unused_resource warnings must have exact parity: warnings={:#?}, unused={:#?}",
        lib_warnings,
        lib_built.unused_media_resources
    );
    assert_eq!(lib_warnings[0].file, "main");
}
