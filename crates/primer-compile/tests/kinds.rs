//! The table of kinds (`refusals::ALL`) and the table of forms from other
//! languages (`foreign::TABLE`), each row run as the kind it is. A kind is earned
//! because its own row is compiled here, not because its id appears in a
//! test's text. The oracle is the compiler's own answer, held to what the
//! row marks by hand:
//!
//! - its wrong program is refused with exactly one refusal, of that
//!   kind's id, covering exactly the text the row marks, at the stage the
//!   row names, with no fault;
//! - its right program compiles, through `compile_with_tests_in`, so the
//!   emitter's kinds and the tests' are reached too; both programs are
//!   handed the folder's other files the row holds (`Example::assets`);
//! - where the refusal of its wrong program carries an edit, putting the
//!   edit in place gives its right program exactly, which compiles: each
//!   wrong program holds the one mistake;
//! - its rule, its fix and each file of both programs are not empty, and
//!   the two programs differ;
//! - no two kinds share an id, across both tables, and each row of the
//!   table of forms from other languages has an id under `foreign.` and is
//!   met at one place of the reader or the checker at least;
//! - an edit is decided by the form and its place alone: a row's form
//!   written in other surroundings is given the same edit, or none, by
//!   the reader and by the checker, and a word the checker refuses from
//!   the table is the one refusal of a program that holds no other
//!   mistake.
//!
//! Every failure is listed at once, with what the compiler answered, so a
//! row can be put right in one pass.

mod support;

use std::collections::BTreeSet;

use primer_compile::foreign::{Found, TABLE, Write};
use primer_compile::refusals::{self, Edit, Example, File, Kind, Mark, Refusal, Refused, Unit, kinds};
use primer_compile::syntax::{Pos, Span};
use primer_compile::{Asset, CheckOptions, Drawing, ExternalPackages, Header, compile_with_tests, compile_with_tests_in, compile_with_tests_options};

const HEADER: Header<'static> = Header { app: "app", experience: "kinds", version: 1 };

/// The files as the compiler takes them.
fn handed(files: &[File]) -> Vec<(&'static str, &'static str)> {
    files.iter().map(|File { path, text }| (*path, *text)).collect()
}

/// A wrong program's files as the compiler takes them: the file its mark
/// names followed by its padding of spaces.
fn padded(example: &Example) -> Vec<(&'static str, String)> {
    let Example { files, root: _, at, stage: _, padding, assets: _, drawings: _, libraries: _, standalone: _, catalog: _, declared_capabilities: _ } = example;
    let mut padded_once = false;
    files
        .iter()
        .map(|File { path, text }| {
            let marked = path.strip_suffix(".pr").unwrap_or(path) == at.file && !padded_once;
            padded_once |= marked;
            (*path, if marked { format!("{text}{}", " ".repeat(*padding)) } else { text.to_string() })
        })
        .collect()
}

/// Builds `(prefixes, modules)` from an example's external declaration files.
fn external_parts(libraries: &[File]) -> (Vec<&'static str>, Vec<(&'static str, &'static str)>) {
    let mut prefixes = Vec::new();
    let mut modules = Vec::new();
    for File { path, text } in libraries {
        let stem = path.strip_suffix(".pr").unwrap_or(path);
        if let Some((prefix, _)) = stem.split_once('/')
            && !prefixes.contains(&prefix)
        {
            prefixes.push(prefix);
        }
        modules.push((*path, *text));
    }
    (prefixes, modules)
}

/// The text of the file a refusal names `file`.
fn text_of(files: &[File], libraries: &[File], file: &str) -> Option<&'static str> {
    files
        .iter()
        .chain(libraries.iter())
        .find(|candidate| candidate.path.strip_suffix(".pr").unwrap_or(candidate.path) == file)
        .map(|found| found.text)
}

/// The place after `text`, read from `start`: a line for each line break,
/// a column for each other character.
fn past(start: Pos, text: &str) -> Pos {
    text.chars().fold(start, |at, c| if c == '\n' { Pos::new(at.line + 1, 1) } else { Pos::new(at.line, at.column + 1) })
}

/// The span the row marks, worked out from the file's text alone.
fn marked(files: &[File], libraries: &[File], mark: &Mark) -> Result<Span, String> {
    let Mark { file, text, nth } = *mark;
    let source = text_of(files, libraries, file).ok_or_else(|| format!("the row marks `{file}`, which is not among its files"))?;
    let (offset, _) =
        source.match_indices(text).nth(nth).ok_or_else(|| format!("the row marks occurrence {nth} of {text:?}, and `{file}` has fewer"))?;
    let start = past(Pos::new(1, 1), &source[..offset]);
    Ok(Span::new(start, past(start, text)))
}

/// The text `at` covers in `source`, for a report.
fn covered(source: &str, at: Span) -> String {
    let offset = |pos: Pos| -> Option<usize> {
        let line_start: usize = source.split_inclusive('\n').take(pos.line.checked_sub(1)? as usize).map(str::len).sum();
        let line = source.get(line_start..)?;
        Some(line_start + line.char_indices().nth(pos.column.checked_sub(1)? as usize).map_or(line.len(), |(index, _)| index))
    };
    match (offset(at.start), offset(at.end)) {
        (Some(start), Some(end)) if start <= end => source.get(start..end).unwrap_or_default().to_string(),
        _ => String::new(),
    }
}

fn place(at: Span) -> String {
    format!("{}:{}-{}:{}", at.start.line, at.start.column, at.end.line, at.end.column)
}

/// What the compiler answered, one line for each refusal and fault.
fn answered(files: &[File], libraries: &[File], refused: &Refused) -> String {
    let mut lines = vec![format!("stage {:?}, {} more", refused.stage, refused.more)];
    for refusal in &refused.refusals {
        let text = text_of(files, libraries, &refusal.file).map(|source| covered(source, refusal.at)).unwrap_or_default();
        lines.push(format!("{} {} {} covering {text:?}: {}", refusal.id, refusal.file, place(refusal.at), refusal.message));
    }
    for fault in &refused.faults {
        lines.push(format!("fault {:?}: {}", fault.place, fault.detail));
    }
    lines.join("\n    ")
}

/// What is wrong with the edit a wrong program's one refusal carries, if
/// anything: put in place, it must give the right program, which compiles.
fn edit_answered(
    refusal: &Refusal,
    handed: &[(&str, &str)],
    assets: &[Asset<'_>],
    drawings: &[Drawing<'_>],
    libraries: &[File],
    catalog: primer_compile::CatalogSpec<'static>,
    declared_capabilities: Option<&'static [&'static str]>,
    root: &str,
    right: &[File],
) -> Option<String> {
    let (prefixes, modules) = external_parts(libraries);
    let external = ExternalPackages { prefixes: &prefixes, modules: &modules, ..Default::default() };
    let options = CheckOptions { assets, drawings, media: &[], external, catalog, declared_capabilities, ..CheckOptions::default() };
    let (edited, answer) = support::run_edit(handed, refusal, |files| compile_with_tests_options(files, options, root, &HEADER))?;
    let right: Vec<(String, String)> = right.iter().map(|File { path, text }| (path.to_string(), text.to_string())).collect();
    if edited != right {
        return Some(format!("its edit gives {edited:?}, not its right program"));
    }
    answer.err().map(|refused| format!("its edit gives a program that is refused:\n    {}", answered(&[], libraries, &refused)))
}

/// What is wrong with one wrong program's answer, if anything.
fn wrong_answered(id: &str, example: &Example, right: &[File]) -> Option<String> {
    let Example { files, root, at, stage, padding: _, assets, drawings, libraries, standalone, catalog, declared_capabilities } = example;
    let expected = match marked(files, libraries, at) {
        Ok(span) => span,
        Err(problem) => return Some(problem),
    };
    let owned = padded(example);
    let handed: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (*path, text.as_str())).collect();
    let (prefixes, modules) = external_parts(libraries);
    let external = ExternalPackages { prefixes: &prefixes, modules: &modules, ..Default::default() };
    let catalog = catalog.unwrap_or_else(|| if *standalone { primer_compile::CatalogSpec::STANDALONE } else { primer_compile::CatalogSpec::HOSTED });
    let options = CheckOptions { assets, drawings, media: &[], external, catalog, declared_capabilities: *declared_capabilities, ..CheckOptions::default() };
    let refused = match compile_with_tests_options(&handed, options, root, &HEADER) {
        Ok(_) => return Some("its wrong program compiles".to_string()),
        Err(refused) => refused,
    };
    let all_sources: Vec<(&str, &str)> = handed.iter().copied().chain(modules.iter().copied()).collect();
    support::assert_places(&refused, &all_sources, root);
    let exact = match refused.refusals.as_slice() {
        [one] => one.id == id && one.file == at.file && one.at == expected,
        _ => false,
    };
    if exact && refused.faults.is_empty() && refused.more == 0 && refused.stage == *stage {
        return edit_answered(&refused.refusals[0], &handed, assets, drawings, libraries, catalog, *declared_capabilities, root, right);
    }
    Some(format!(
        "expected {id} at {} {} covering {:?}, stage {stage:?}; answered:\n    {}",
        at.file,
        place(expected),
        at.text,
        answered(files, libraries, &refused)
    ))
}

#[test]
fn each_kind_is_earned_by_its_own_row() {
    let mut failures = Vec::new();
    let mut ids = BTreeSet::new();
    let all: Vec<Kind> = kinds().collect();
    for kind in &all {
        let Kind { id, unit, rule, fix, wrong, right } = kind;
        let mut fail = |what: String| failures.push(format!("{id}: {what}"));
        // Every kind says what one mistake of it is. A mistake that is how
        // a whole file is written is one the reader finds, line by line;
        // one about the whole compile is raised at the start of a file.
        if *unit == Unit::File && !refusals::reader_gives(id) {
            fail("its mistake is a whole file's, and the reader does not give it".to_string());
        }
        if *unit == Unit::Compile && !refusals::ABOUT_A_WHOLE_FILE.iter().any(|whole| whole.id == *id) {
            fail("its mistake is the whole compile's, and it is not raised at the start of a file".to_string());
        }
        if !ids.insert(*id) {
            fail("another kind has this id".to_string());
        }
        if rule.trim().is_empty() || fix.trim().is_empty() {
            fail("its rule or its fix is empty".to_string());
        }
        let Example { files, root, at: _, stage: _, padding: _, assets, drawings, libraries, standalone, catalog, declared_capabilities } = wrong;
        if files.is_empty() || right.is_empty() || files.iter().chain(right.iter()).chain(libraries.iter()).any(|File { path, text }| path.is_empty() || text.trim().is_empty()) {
            fail("a program with no files, or a file with no path or no text".to_string());
        }
        if files == right {
            fail("its wrong program and its right program are the same".to_string());
        }
        if let Some(problem) = wrong_answered(id, wrong, right) {
            fail(problem);
        }
        let (prefixes, modules) = external_parts(libraries);
        let external = ExternalPackages { prefixes: &prefixes, modules: &modules, ..Default::default() };
        let catalog = catalog.unwrap_or_else(|| if *standalone { primer_compile::CatalogSpec::STANDALONE } else { primer_compile::CatalogSpec::HOSTED });
        let options = CheckOptions { assets, drawings, media: &[], external, catalog, declared_capabilities: *declared_capabilities, ..CheckOptions::default() };
        match compile_with_tests_options(&handed(right), options, root, &HEADER) {
            Ok(_) => {}
            Err(refused) => fail(format!("its right program is refused:\n    {}", answered(right, libraries, &refused))),
        }
    }
    for row in TABLE {
        if !row.kind.id.starts_with("foreign.") || row.found.is_empty() || row.form.is_empty() || row.message.trim().is_empty() {
            failures.push(format!("{}: a row of the table of forms from other languages needs an id under `foreign.`, a form, a place and a message", row.kind.id));
        }
    }
    assert!(failures.is_empty(), "{} of {} kinds:\n{}", failures.len(), all.len(), failures.join("\n"));
}

/// `text` with its line `line` (from 1) put through `change`, which may
/// give more than one line.
fn with_line(text: &str, line: u32, change: impl Fn(&str) -> String) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    if let Some(found) = lines.get_mut((line as usize).saturating_sub(1)) {
        *found = change(found);
    }
    lines.join("\n")
}

/// `line` split at its indentation.
fn indented(line: &str) -> (&str, &str) {
    let text = line.trim_start_matches([' ', '\t']);
    (&line[..line.len() - text.len()], text)
}

/// An edit, as placed from the start of the refusal it belongs to: its
/// start and end, in columns from there on the same line, and its text.
fn from_refusal(at: Span, write: Option<&Edit>) -> Option<(i64, i64, String)> {
    let edit = write?;
    let column = |pos: Pos| i64::from(pos.column) - i64::from(at.start.column);
    (edit.at.start.line == at.start.line).then(|| (column(edit.at.start), column(edit.at.end), edit.text.clone()))
}

/// An edit is decided by the form alone: the rows of the table whose wrong
/// program is given an edit, each with its form's line written again in
/// other surroundings. Wherever the form is still refused there, it is
/// given the same edit, at the same place from the form, unless the
/// surroundings change the form's own place, as the row's `found` and its
/// kind of edit name it: a comment after a space other than an
/// ASCII space or tab is not where a comment starts, and a form that must
/// end its line, or a comment that must, does not once code follows it.
/// The surroundings: a line under it, one more space of indent, a
/// non-breaking space before it, and another mistake after it.
#[test]
fn an_edit_is_the_same_whatever_stands_around_the_form() {
    let around: [(&str, fn(&str) -> String); 4] = [
        ("a line under it", |line| {
            let (indent, _) = indented(line);
            format!("{line}\n{indent}  exit")
        }),
        ("one more space of indent", |line| format!(" {line}")),
        ("a non-breaking space before it", |line| {
            let (indent, text) = indented(line);
            format!("{indent}\u{a0}{text}")
        }),
        ("another mistake after it", |line| format!("{line} $")),
    ];
    let mut failures = Vec::new();
    let mut rows = 0usize;
    for row in TABLE {
        let Example { root, at, assets, drawings, .. } = &row.kind.wrong;
        let owned = padded(&row.kind.wrong);
        let handed: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (*path, text.as_str())).collect();
        let Err(refused) = compile_with_tests_in(&handed, assets, drawings, root, &HEADER) else { continue };
        let Some(first) = refused.refusals.first() else { continue };
        let Some(edit) = from_refusal(first.at, first.write.as_ref()) else { continue };
        rows += 1;
        let line = first.at.start.line;
        let Some(text) = owned.iter().find(|(path, _)| path.strip_suffix(".pr").unwrap_or(path) == at.file).map(|(_, text)| text.as_str()) else { continue };
        let written = text.split('\n').nth(line as usize - 1).unwrap_or_default().to_string();
        let mut sources: Vec<(&str, String)> = around.iter().map(|(name, change)| (*name, with_line(text, line, change))).collect();
        let (_, own) = indented(&written);
        sources.push(("beneath a task, after its schedule", format!("component App\n  task w  when here\n    after(1d, start)\n    {own}\n  action start\n    exit\n")));
        for (name, source) in sources {
            let expected = match (name, row.write) {
                ("a non-breaking space before it", Write::Comment(_)) => None,
                // A comment to the end of its line takes in what follows.
                ("another mistake after it", Write::Comment("")) => Some((edit.0, edit.1 + 2, format!("{} $", edit.2))),
                ("another mistake after it", Write::Last | Write::Comment(_)) => None,
                _ => Some(edit.clone()),
            };
            for refusal in primer_compile::read(&source).refusals.iter().filter(|refusal| refusal.id == row.kind.id) {
                let given = from_refusal(refusal.at, refusal.write.as_ref());
                if given != expected {
                    failures.push(format!("{} with {name}: given {given:?}, not {expected:?}\n{source}", row.kind.id));
                }
            }
        }
    }
    assert!(rows > 0, "some row's wrong program is given an edit");
    assert!(failures.is_empty(), "{} failures over {rows} rows:\n{}", failures.len(), failures.join("\n"));
}

/// A root that presents `Home`, whose view holds `lines`, each indented
/// beneath a `column`.
fn screen(lines: &str) -> String {
    let lines: String = lines.split('\n').map(|line| format!("      {line}\n")).collect();
    format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  state open = false\n  action toggle\n    open = not open\n  view\n    column\n{lines}"
    )
}

/// A surrounding of a word at one of the checker's places: its name, the
/// program it writes around the word, and how many refusals that program
/// gives in all (`None`: not counted, where another place's answer may
/// stand beside the word's).
type Around = (&'static str, fn(&str) -> String, Option<usize>);

/// A name nothing declares, read as a value, called and run.
const AROUND_A_NAME: &[Around] = &[
    ("in a derive", |word| format!("component App\n  state picked: option<string> = none\n  derive shown = match picked {{ case some(picked) => picked, case none => {word} }}\n"), Some(1)),
    ("inside a condition", |word| format!("component App\n  state picked: option<string> = none\n  state done = false\n  action check\n    if picked == {word}\n      done = true\n"), Some(1)),
    ("as an argument", |word| format!("fn same(x: option<string>): option<string> = x\n\ncomponent App\n  derive shown = same({word})\n"), Some(1)),
    ("called for a value", |word| format!("component App\n  derive shown = {word}(1)\n"), Some(1)),
    ("alone on a line of an action", |word| format!("component App\n  state done = false\n  action run\n    done = true\n    {word}\n"), Some(1)),
    ("called on a line of an action", |word| format!("component App\n  state done = false\n  action run\n    done = true\n    {word}(done)\n"), Some(1)),
    ("as an element's event", |word| screen(&format!("button press={word}\n  text \"More\"")), Some(1)),
    ("with another mistake on the line", |word| format!("component App\n  state picked: option<string> = none\n  derive shown = match picked {{ case some(picked) => missing, case none => {word} }}\n"), Some(2)),
];

/// A name written as a type.
const AROUND_A_TYPE: &[Around] = &[
    ("in a state that may be none", |word| format!("component App\n  state chosen: option<{word}> = none\n"), Some(1)),
    ("in a list type", |word| format!("component App\n  state chosen: {word}[] = []\n"), Some(1)),
    ("in a function's parameter", |word| format!("fn first(x: {word}): number = 1\n\ncomponent App\n"), Some(1)),
    ("in what an action receives", |word| format!("component App\n  state done = false\n  action pick(chosen: {word})\n    done = true\n"), Some(1)),
    ("in a prop type", |word| format!("routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home(chosen=none)\n\ncomponent Home\n  props\n    chosen: option<{word}>\n  view\n    text \"Plans\"\n"), None),
    ("with another mistake on the line", |word| format!("component App\n  state chosen: {word} = missing\n"), None),
];

/// A tag of a view.
const AROUND_A_TAG: &[Around] = &[
    ("with content", |word| screen(&format!("{word} \"Welcome\"")), Some(1)),
    ("holding an element", |word| screen(&format!("{word}\n  text \"Welcome\"")), Some(1)),
    ("with attributes", |word| screen(&format!("{word} id=\"title\" padding=4\n  text \"Welcome\"")), Some(1)),
    ("inside a condition", |word| screen(&format!("if open\n  {word} \"Welcome\"\nelse\n  text \"Bye\"")), Some(1)),
    ("with another mistake on the line", |word| screen(&format!("{word} \"Welcome\" press=missing")), Some(1)),
];

/// An attribute's name.
const AROUND_AN_ATTRIBUTE: &[Around] = &[
    ("first on its tag", |word| screen(&format!("button {word}=toggle\n  text \"More\"")), Some(1)),
    ("among other attributes", |word| screen(&format!("button id=\"more\" {word}=toggle padding=4\n  text \"More\"")), Some(1)),
    ("on a line beneath its tag", |word| screen(&format!("button\n  {word}=toggle\n  text \"More\"")), Some(1)),
    ("on text", |word| screen(&format!("text \"Welcome\" {word}=\"title\"")), Some(1)),
    ("with another mistake on the line", |word| screen(&format!("button {word}=toggle padding=missing\n  text \"More\"")), Some(2)),
];

/// An edit is decided by the word and its place alone, at the checker's
/// places too: each row the checker looks up, its form written in several
/// surroundings at each of its places, is refused once, with exactly the
/// form covered, and given the same edit at the same place from the form
/// (the row's `nux` over the form, where its kind of edit is a swap and
/// the reader reads the text the swap writes there), or none. Where the form is the program's one mistake, its refusal is the
/// program's one refusal: nothing it holds or stands in is refused again.
/// Each edit is run ([`support::run_edit`]).
#[test]
fn an_edit_from_the_checker_is_the_same_whatever_stands_around_the_word() {
    let mut failures = Vec::new();
    let mut met = 0usize;
    for row in TABLE {
        let expected = match row.write {
            Write::Swap => Some((0, row.form.chars().count() as i64, row.nux.to_string())),
            _ => None,
        };
        for place in row.found {
            let around = match place {
                Found::Name => AROUND_A_NAME,
                Found::Type => AROUND_A_TYPE,
                Found::Tag => AROUND_A_TAG,
                Found::Attribute => AROUND_AN_ATTRIBUTE,
                _ => continue,
            };
            for (name, program, count) in around {
                let source = program(row.form);
                let handed = [("main.pr", source.as_str())];
                let mut fail = |what: String| failures.push(format!("{} {name}: {what}\n{source}", row.kind.id));
                let refused = match compile_with_tests(&handed, "main", &HEADER) {
                    Ok(_) => {
                        fail("compiles".to_string());
                        continue;
                    }
                    Err(refused) => refused,
                };
                let answer = answered(&[], &[], &refused);
                let found: Vec<&Refusal> = refused.refusals.iter().filter(|refusal| refusal.id == row.kind.id).collect();
                let [one] = found.as_slice() else {
                    fail(format!("not refused once with its id:\n    {answer}"));
                    continue;
                };
                met += 1;
                if covered(&source, one.at) != row.form {
                    fail(format!("covers {:?}", covered(&source, one.at)));
                }
                if count.is_some_and(|count| refused.refusals.len() != count) {
                    fail(format!("{} refusals, not {count:?}:\n    {answer}", refused.refusals.len()));
                }
                let given = from_refusal(one.at, one.write.as_ref());
                // A swap is offered only where the reader reads it and the
                // whole-program edit trial accepts it: removing this refusal
                // without adding a new one. Where offered, it is the row's
                // exact swap; where withheld, applying the swap breaks the
                // program.
                let swap = Edit { at: one.at, text: row.nux.to_string() };
                let expected = expected.clone().filter(|_| support::edit_reads(&source, &swap).is_ok());
                if let Some(want) = &expected {
                    if let Some(got) = &given {
                        if got != want {
                            fail(format!("given {given:?}, not {expected:?}"));
                        }
                        support::run_edit(&handed, one, |files| compile_with_tests(files, "main", &HEADER));
                    } else {
                        let swapped = support::with_edit(&source, &swap);
                        if compile_with_tests(&[("main.pr", swapped.as_str())], "main", &HEADER).is_ok() {
                            fail(format!("withheld swap {want:?} that compiles cleanly"));
                        }
                    }
                } else if given.is_some() {
                    fail(format!("given {given:?}, not None"));
                }
            }
        }
    }
    assert!(met > 100, "{met} words met");
    assert!(failures.is_empty(), "{} failures over {met} words:\n{}", failures.len(), failures.join("\n"));
}
