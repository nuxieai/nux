//! The mistake corpus (`fixtures/mistakes`): Stillwater with one mistake
//! each, the kind an author who knows other languages and not Nux would
//! plausibly make. Each case is one of Stillwater's six files with the
//! mistake in it, its test file (`main.test`) among them; the others are
//! `fixtures/stillwater` unchanged. A case whose file is one Stillwater
//! does not have, a test file or another, is added beside its six files. A case whose
//! mistake takes two files names both, joined by `+` (`main+main.test`).
//! Every case is checked beside the folder's other files that
//! `assets.tsv` lists ([`support::corpus_assets`]).
//!
//! Each case lives in its own folder under `fixtures/mistakes/cases/<number>-<slug>/`:
//! `case.tsv` records what the compiler answers that case today (refused,
//! with the first refusal's id and place, or compiles), and `answer.txt`
//! records what the compiler says in full (`primer-folder`'s tests hold a
//! folder's compile to `answer.txt`). These tests hold the compiler to
//! each case's `case.tsv`, so a change to what it answers shows as a
//! changed row. Some cases compile and should not; they are recorded as
//! they are.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use primer_compile::refusals::Refused;
use primer_compile::{Header, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "stillwater", version: 1 };

/// Stillwater's files, the root first and its test file last.
const FILES: [&str; 6] = ["main", "paywall", "plan-card", "screens", "done", "main.test"];

fn crate_dir() -> PathBuf {
    PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")))
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Stillwater's six files, each a path and its text.
fn stillwater() -> Vec<(String, String)> {
    FILES.iter().map(|file| (format!("{file}.pr"), read(crate_dir().join(format!("fixtures/stillwater/{file}.pr"))))).collect()
}

/// One case of the mistake corpus: either in its own folder under `cases/`
/// or a not-yet-converted legacy row in `cases.tsv`.
struct Case {
    number: String,
    slug: String,
    file: String,
    answer: Answer,
    legacy: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Compiles,
    /// The first refusal's id, and where it starts and ends: line and
    /// column each.
    Refused { id: String, start: (u32, u32), end: (u32, u32) },
}

fn line_column(text: &str) -> (u32, u32) {
    let (line, column) = text.split_once(':').unwrap_or_else(|| panic!("`{text}` is not line:column"));
    (line.parse().expect("a line"), column.parse().expect("a column"))
}

fn cases_dir() -> PathBuf {
    crate_dir().join("fixtures/mistakes/cases")
}

/// Per-case folder names directly under `cases/` (directories without `.`;
/// plain files and dotted directories belong to legacy rows in `cases.tsv`).
fn case_dirs() -> Vec<String> {
    let dir = cases_dir();
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(|entry| {
            let entry = entry.expect("a case entry");
            if !entry.file_type().expect("a case's type").is_dir() {
                return None;
            }
            let name = entry.file_name().into_string().expect("a UTF-8 folder name");
            (!name.contains('.')).then_some(name)
        })
        .collect();
    names.sort();
    names
}

fn parse_case_row(line: &str, source: &Path, legacy: bool) -> Case {
    let cells: Vec<&str> = line.split('\t').collect();
    let [number, slug, file, _habit, _meant, answer, rest @ ..] = cells.as_slice() else { panic!("{}: a short row: {line}", source.display()) };
    let answer = match (*answer, rest) {
        ("compiles", []) => Answer::Compiles,
        ("refused", [id, start, end]) => Answer::Refused { id: id.to_string(), start: line_column(start), end: line_column(end) },
        _ => panic!("{}: an answer that is neither: {line}", source.display()),
    };
    Case { number: number.to_string(), slug: slug.to_string(), file: file.to_string(), answer, legacy }
}

fn table() -> Vec<Case> {
    let root = cases_dir();
    let mut cases: Vec<Case> = case_dirs()
        .into_iter()
        .map(|dir_name| {
            let path = root.join(&dir_name).join("case.tsv");
            let mut rows = read(path.clone())
                .lines()
                .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 1, "{}: expected exactly one case row, found {}", path.display(), rows.len());
            let line = rows.pop().expect("one row");
            let case = parse_case_row(&line, &path, false);
            assert_eq!(case.folder(), dir_name, "{}: folder name must match `<number>-<slug>`", path.display());
            case
        })
        .collect();
    let legacy_table = crate_dir().join("fixtures/mistakes/cases.tsv");
    if legacy_table.is_file() {
        for line in read(legacy_table.clone()).lines().filter(|line| !line.starts_with('#') && !line.trim().is_empty()) {
            cases.push(parse_case_row(line, &legacy_table, true));
        }
    }
    cases
}

impl Case {
    /// The case's folder name under `cases/`.
    fn folder(&self) -> String {
        format!("{}-{}", self.number, self.slug)
    }

    /// The case's files, by path without `.pr`: one, or two joined by
    /// `+`.
    fn files(&self) -> impl Iterator<Item = &str> {
        self.file.split('+')
    }

    /// The relative path of each of its `.pr` files inside its folder
    /// (for a folder case) or under `cases/` (for a legacy row).
    fn names(&self) -> impl Iterator<Item = String> + '_ {
        self.files().map(move |file| if self.legacy { format!("{}-{}.{file}.pr", self.number, self.slug) } else { format!("{file}.pr") })
    }
}

/// Stillwater's files with each of the case's files in place of its own,
/// or added beside them when Stillwater has no file of its path.
fn files_of(case: &Case, stillwater: &[(String, String)]) -> Vec<(String, String)> {
    let mut files = stillwater.to_vec();
    let cases_root = cases_dir();
    for file in case.files() {
        let own = format!("{file}.pr");
        let path = if case.legacy { cases_root.join(format!("{}-{}.{own}", case.number, case.slug)) } else { cases_root.join(case.folder()).join(&own) };
        let wrong = read(path);
        match files.iter_mut().find(|(path, _)| *path == own) {
            Some((_, text)) => *text = wrong,
            None => files.push((own, wrong)),
        }
    }
    files
}

fn answer(refused: &Refused) -> Answer {
    let first = refused.refusals.first().unwrap_or_else(|| panic!("a refusal, not only faults of the compiler's own: {refused:#?}"));
    Answer::Refused {
        id: first.id.to_string(),
        start: (first.at.start.line, first.at.start.column),
        end: (first.at.end.line, first.at.end.column),
    }
}

/// Every case is answered as the table records: refused, with the first
/// refusal's id and place, or compiles. Every refusal's place lies inside
/// its file and covers text.
#[test]
fn each_case_is_answered_as_recorded() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let cases = table();
    assert!(!cases.is_empty(), "the corpus has cases");
    let mut changed = Vec::new();
    for case in &cases {
        let owned = files_of(case, &stillwater);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let found = match compile_with_tests_in(&files, assets, &[], "main", &HEADER) {
            Ok(_) => Answer::Compiles,
            Err(refused) => {
                support::assert_places(&refused, &files, "main");
                answer(&refused)
            }
        };
        if found != case.answer {
            changed.push(format!("{} {}: recorded {:?}, answered {found:?}", case.number, case.slug, case.answer));
        }
    }
    assert!(changed.is_empty(), "cases answered otherwise than recorded:\n{}", changed.join("\n"));
}

/// The refusals of `after`, a program with the edit of `first` in place,
/// that `before`, the case's own, did not have: each place of `before` in
/// the file the edit is in read past the edit ([`support::moved`]). A
/// refusal of the same id and message as one of `before` that stood for
/// more of its kind ([`primer_compile::refusals::Refusal::repeats`]) is not
/// new: it was one of those.
fn added(before: &Refused, first: &primer_compile::refusals::Refusal, after: &Refused) -> Vec<String> {
    let Some(edit) = first.write.as_ref() else { return Vec::new() };
    let place = |refusal: &primer_compile::refusals::Refusal| if refusal.file == first.file { support::moved(refusal.at.start, edit) } else { refusal.at.start };
    let held: Vec<(&str, &str, primer_compile::syntax::Pos)> = before.refusals.iter().filter(|refusal| !std::ptr::eq(*refusal, first)).map(|refusal| (refusal.id, refusal.file.as_str(), place(refusal))).collect();
    let repeated: Vec<(&str, &str, &str)> = before.refusals.iter().filter(|refusal| refusal.repeats > 0).map(|refusal| (refusal.id, refusal.file.as_str(), refusal.message.as_str())).collect();
    after
        .refusals
        .iter()
        .filter(|refusal| !held.contains(&(refusal.id, refusal.file.as_str(), refusal.at.start)) && !repeated.contains(&(refusal.id, refusal.file.as_str(), refusal.message.as_str())))
        .map(|refusal| format!("{} {}:{}:{} {}", refusal.id, refusal.file, refusal.at.start.line, refusal.at.start.column, refusal.message))
        .collect()
}

/// For every case whose first refusal carries an edit, putting the edit in
/// place removes that refusal, puts in no form of the table
/// ([`support::run_edit`]), and gives a program refused nothing the case
/// was not refused already ([`added`]): the promise of every edit, that it
/// removes the refusal it is attached to and never produces a wrong
/// program. A case refused more than it lists is held to removing its
/// refusal alone.
#[test]
fn each_first_edit_removes_its_refusal_and_adds_none() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    let (mut run, mut failures) = (0, Vec::new());
    for case in &table() {
        let owned = files_of(case, &stillwater);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let Err(refused) = compile_with_tests_in(&files, assets, &[], "main", &HEADER) else { continue };
        let Some(first) = refused.refusals.first() else { continue };
        let Some((_, after)) = support::run_edit(&files, first, compile) else { continue };
        run += 1;
        let added = match &after {
            Err(after) if refused.more == 0 => added(&refused, first, after),
            _ => Vec::new(),
        };
        if !added.is_empty() {
            failures.push(format!("{} {} {}: the edit `{}` adds {added:?}", case.number, case.slug, first.id, first.write.as_ref().map_or("", |edit| edit.text.as_str())));
        }
    }
    let mut log = std::io::stderr();
    let _ = writeln!(log, "FIRST EDITS RUN {run}");
    assert!(run > 0, "no case's first refusal carries an edit");
    assert!(failures.is_empty(), "{} cases whose first edit adds a refusal:\n{}", failures.len(), failures.join("\n"));
}

/// Each choice `c ? a : b` of Stillwater's files and of each case's files,
/// written in the old form `if c then a else b` in its place, alone and
/// then with every other choice of its file, is given back by the edits of
/// the `value.if_then` refusals the reader gives
/// ([`support::choices_given_back`]): the same text but for brackets, read
/// as before, and a program that compiles as it did. A choice on a line
/// the reader refuses is not in its tree, and is not written old.
#[test]
fn each_choice_written_old_is_given_back() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let mut programs: Vec<(String, Answer, Vec<(String, String)>, Vec<String>)> = Vec::new();
    programs.push(("stillwater".to_string(), Answer::Compiles, stillwater.clone(), FILES.iter().map(|file| format!("{file}.pr")).collect()));
    for case in table() {
        let owned = files_of(&case, &stillwater);
        let own: Vec<String> = case.files().map(|file| format!("{file}.pr")).collect();
        programs.push((format!("{} {}", case.number, case.slug), case.answer, owned, own));
    }
    let (mut ways, mut files, mut failures) = (0, 0, Vec::new());
    for (name, answer, owned, own) in &programs {
        for path in own {
            let text = &owned.iter().find(|(held, _)| held == path).expect("a file of the program").1;
            let compiles = |back: &str| {
                let files: Vec<(&str, &str)> = owned.iter().map(|(held, text)| (held.as_str(), if held == path { back } else { text.as_str() })).collect();
                let found = match compile_with_tests_in(&files, assets, &[], "main", &HEADER) {
                    Ok(_) => Answer::Compiles,
                    Err(refused) => self::answer(&refused),
                };
                if found == *answer { Ok(()) } else { Err(format!("{found:?}, not {answer:?}")) }
            };
            let written = support::choices_given_back(&format!("{name} {path}"), text, compiles, &mut failures);
            ways += written;
            files += usize::from(written > 0);
        }
    }
    let mut log = std::io::stderr();
    let _ = writeln!(log, "CHOICES WRITTEN OLD files={files} ways={ways}");
    assert!(ways > 0, "Stillwater and the corpus hold choices");
    assert!(failures.is_empty(), "{} choices written old and not given back, the first:\n{}", failures.len(), failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n\n"));
}

/// Each choice by value of Stillwater's files and of each case's files,
/// written as the `match` it stood for before a `match` took only a value
/// that may be `none` ([`support::choices_by_value_as_matches`]), and
/// each of Stillwater's chains of `if` lines closed by an `else`
/// ([`support::chains_closed`]) so written, is
/// refused at the value matched (`match.subject`). One written simply
/// ([`support::MatchWritten::simple`]) is given an edit; any other may be
/// given none (withheld). Every edit offered gives the choice back: the
/// text expected, which compiles as that text does. A file the reader
/// refuses is left out: the checker reads none of it. In a case refused as
/// written, a `match` whose refusal does not come or comes without an edit
/// (the edited program would be refused for the case's own mistake) is
/// counted as masked, not failed. Each `match` is also written with what
/// it matches in brackets over two lines, and again with a comment inside
/// those brackets: neither is written simply, and the second is given no
/// edit, or one that keeps the comment. Stillwater's choices are far from
/// the limits a whole choice meets where it is written; those are proven
/// at their bounds by `check_refusals`'
/// `a_match_written_whole_stays_within_the_limits_of_its_place`.
#[test]
fn each_choice_by_value_written_as_a_match_is_given_back() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let mut programs: Vec<(String, Vec<(String, String)>, Vec<String>)> = Vec::new();
    programs.push(("stillwater".to_string(), stillwater.clone(), FILES.iter().map(|file| format!("{file}.pr")).collect()));
    // Stillwater with its chains of `if` lines closed by an `else`, so a
    // chain is written as a `match` that covers every value.
    let closed: Vec<(String, String)> = stillwater.iter().map(|(path, text)| (path.clone(), support::chains_closed(text))).collect();
    assert_ne!(closed, stillwater, "Stillwater holds a chain that ends with `else if`");
    programs.push(("stillwater, its chains closed".to_string(), closed, FILES.iter().map(|file| format!("{file}.pr")).collect()));
    for case in table() {
        let owned = files_of(&case, &stillwater);
        let own: Vec<String> = case.files().map(|file| format!("{file}.pr")).collect();
        programs.push((format!("{} {}", case.number, case.slug), owned, own));
    }
    let (mut ways, mut masked, mut withheld, mut kinds, mut failures) = (0, 0, 0, [0usize; 3], Vec::new());
    let (mut simple, mut offered) = (0usize, 0usize);
    for (name, owned, own) in &programs {
        let answer = |path: &str, text: &str| {
            let files: Vec<(&str, &str)> = owned.iter().map(|(held, own)| (held.as_str(), if held == path { text } else { own.as_str() })).collect();
            match compile_with_tests_in(&files, assets, &[], "main", &HEADER) {
                Ok(_) => Ok(Answer::Compiles),
                Err(refused) => Err(refused),
            }
        };
        for path in own {
            let text = &owned.iter().find(|(held, _)| held == path).expect("a file of the program").1;
            if !primer_compile::read(text).refusals.is_empty() {
                continue;
            }
            let stem = path.strip_suffix(".pr").unwrap_or(path);
            let refused_as_written = answer(path, text).is_err();
            for way in support::choices_by_value_as_matches(text) {
                ways += 1;
                kinds[usize::from(way.what.contains("`if`")) + 2 * usize::from(way.what.contains("pages"))] += 1;
                let named = format!("{name} {path}, {}", way.what);
                let refused = match answer(path, &way.old) {
                    Ok(_) => {
                        failures.push(format!("{named}: written as a `match`, it compiles:\n{}", way.old));
                        continue;
                    }
                    Err(refused) => refused,
                };
                let found = refused.refusals.iter().find(|refusal| refusal.id == "match.subject" && refusal.file == stem && refusal.at.start == way.subject);
                simple += usize::from(way.simple);
                // A comment inside the brackets: refused there, and given no
                // edit, or one that keeps the comment.
                if let Some(comment) = &way.comment {
                    match found {
                        None if refused_as_written => masked += 1,
                        None => failures.push(format!("{named}: no `match.subject` at {:?}:\n{}", way.subject, way.old)),
                        Some(refusal) => match &refusal.write {
                            None => withheld += 1,
                            Some(edit) if support::with_edit(&way.old, edit).contains(comment.as_str()) => offered += 1,
                            Some(_) => failures.push(format!("{named}: the edit loses the comment `{comment}`:\n{}", way.old)),
                        },
                    }
                    continue;
                }
                let write = found.and_then(|refusal| refusal.write.as_ref());
                // A `match` not written simply keeps its refusal and its fix,
                // and may be given no edit.
                if write.is_none() && found.is_some() && !way.simple {
                    withheld += 1;
                    continue;
                }
                // Refused as written, the program's own mistake comes first,
                // or its edit is withheld: the edit would not compile either.
                if refused_as_written && write.is_none() {
                    masked += 1;
                    continue;
                }
                let Some(edit) = write else {
                    let ids: Vec<String> = refused.refusals.iter().map(|refusal| format!("{} {}:{}", refusal.id, refusal.at.start.line, refusal.at.start.column)).collect();
                    failures.push(format!("{named}: no `match.subject` with an edit at {:?}, but {ids:?}:\n{}", way.subject, way.old));
                    continue;
                };
                offered += 1;
                let back = support::with_edit(&way.old, edit);
                if back != way.back {
                    failures.push(format!("{named}: given back as\n{back}\nnot\n{}", way.back));
                    continue;
                }
                let given = answer(path, &back).map_err(|refused| self::answer(&refused));
                let expected = answer(path, &way.back).map_err(|refused| self::answer(&refused));
                if given != expected {
                    failures.push(format!("{named}: given back, it answers {given:?}, not {expected:?}"));
                }
            }
        }
    }
    let mut log = std::io::stderr();
    let _ = writeln!(
        log,
        "MATCHES WRITTEN OLD ways={ways} values={} chains={} pages={} simple={simple} masked={masked} offered={offered} withheld={withheld}",
        kinds[0], kinds[1], kinds[2]
    );
    assert!(kinds.iter().all(|count| *count > 0), "Stillwater and the corpus hold each kind: {kinds:?}");
    assert!(offered > 0, "a `match` written simply is given the edit");
    assert!(withheld > 0, "a `match` not written simply, and one with a comment inside its brackets, is given no edit");
    assert!(masked * 4 < ways, "most `match`es are reached: {masked} of {ways} masked");
    assert!(failures.is_empty(), "{} of {ways} written as a `match` and not given back, the first:\n{}", failures.len(), failures.iter().take(5).cloned().collect::<Vec<_>>().join("\n\n"));
}

/// Case 299 states the customer's last page as an `option<Entry>` field of
/// the shape the server answers, to fill `kept: option<Entry>` from it. Its refusal
/// says to hand the value the host needs; the same program with the page
/// kept as its name compiles, once each test step that answers `customer`
/// gives the field the case adds.
#[test]
fn a_hosts_page_kept_in_its_own_type_compiles() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let case = table().into_iter().find(|case| case.number == "299").expect("case 299");
    let wrong = files_of(&case, &stillwater);
    let files: Vec<(&str, &str)> = wrong.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = compile_with_tests_in(&files, assets, &[], "main", &HEADER).expect_err("case 299 is refused");
    let first = refused.refusals.first().expect("a refusal");
    assert_eq!(first.id, "entry.value");
    assert_eq!(
        first.fix,
        "Hand the value the host needs: `e.name`, `e.params.id`."
    );
    let right: Vec<(String, String)> = wrong
        .iter()
        .map(|(path, text)| {
            let text = text
                .replace("  last_page: option<Entry>\n", "  last_page: option<string>\n")
                .replace("  state kept: option<Entry> = none\n", "  state kept: option<string> = none\n")
                .replace(
                    "    if match kept { case some(kept) => kept.name == \"offer\", case none => false }\n",
                    "    if kept == some(\"offer\")\n",
                )
                .replace("  customer answers plan=", "  customer answers last_page=none plan=");
            (path.clone(), text)
        })
        .collect();
    assert_ne!(right, wrong, "the fix is put in place");
    let files: Vec<(&str, &str)> = right.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    compile_with_tests_in(&files, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// Case 335 keeps the page she closed the paywall on, `kept: option<Entry>`, and
/// a task's `when` reads it. Its refusal says a task's `when` is judged
/// from what is saved, and to keep what the condition needs in a state of
/// its own; the same program with `has_kept`, set where the entry is
/// kept, read by the task's `when`, compiles.
#[test]
fn an_entry_a_task_reads_kept_as_a_flag_of_its_own_compiles() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let case = table().into_iter().find(|case| case.number == "335").expect("case 335");
    let wrong = files_of(&case, &stillwater);
    let files: Vec<(&str, &str)> = wrong.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = compile_with_tests_in(&files, assets, &[], "main", &HEADER).expect_err("case 335 is refused");
    let first = refused.refusals.first().expect("a refusal");
    assert_eq!(first.id, "entry.value");
    assert_eq!(first.message, "a task's `when` and `key` are judged from what is saved, and an entry is not saved");
    assert_eq!(first.fix, "Keep what the condition needs in a state of its own, set where the entry is kept: `has_kept = true`, `kept_name = e.name`.");
    let right: Vec<(String, String)> = wrong
        .iter()
        .map(|(path, text)| {
            let text = text
                .replace("  state kept: option<Entry> = none\n", "  state kept: option<Entry> = none\n  state has_kept = false\n")
                .replace("    kept = top(nav)\n", "    kept = top(nav)\n    has_kept = true\n")
                .replace("  task remind  when kept != none\n", "  task remind  when has_kept\n")
                .replace("    kept = none\n    offer_due = true\n", "    kept = none\n    has_kept = false\n    offer_due = true\n");
            (path.clone(), text)
        })
        .collect();
    assert_ne!(right, wrong, "the fix is put in place");
    let files: Vec<(&str, &str)> = right.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    compile_with_tests_in(&files, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// A case of the corpus, `number`, its files in place of Stillwater's,
/// the case's own files changed by `change`: the case's first refusal
/// before, and the fixed files' answer after.
fn followed(number: &str, change: impl Fn(&str) -> String) -> (primer_compile::refusals::Refusal, Result<(), Refused>) {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let case = table().into_iter().find(|case| case.number == number).expect("the case");
    let wrong = files_of(&case, &stillwater);
    let files: Vec<(&str, &str)> = wrong.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = compile_with_tests_in(&files, assets, &[], "main", &HEADER).expect_err("the case is refused");
    let first = refused.refusals.first().expect("a refusal").clone();
    let own: Vec<String> = case.files().map(|file| format!("{file}.pr")).collect();
    let right: Vec<(String, String)> =
        wrong.iter().map(|(path, text)| (path.clone(), if own.contains(path) { change(text) } else { text.clone() })).collect();
    assert_ne!(right, wrong, "the fix is put in place");
    let files: Vec<(&str, &str)> = right.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    (first, compile_with_tests_in(&files, assets, &[], "main", &HEADER).map(|_| ()))
}

/// Case 412 chooses what runs after a purchase with a `match` on its
/// status, each case written `case completed:`. A `match` takes a value
/// that may be `none`, and the status is never `none`: it is refused at
/// the status (`match.subject`), the `case` words with it read past, with
/// the fix that writes the `match` as an `if` and an `else if` for each
/// status after the first, the last an `else`, each status compared as
/// quoted text, though the cases write it bare. Its first case runs three
/// lines, so the `match` is not written simply and is given no edit. With
/// the fix followed by hand the program compiles.
#[test]
fn a_match_on_a_status_with_case_words_compiles_once_its_fix_is_followed() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let case = table().into_iter().find(|case| case.number == "412").expect("case 412");
    let files = files_of(&case, &stillwater);
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = compile_with_tests_in(&handed, assets, &[], "main", &HEADER).expect_err("case 412 is refused");
    let first = refused.refusals.first().expect("a refusal");
    assert_eq!((first.id, first.message.as_str()), ("match.subject", "a `match` takes a value that may be `none`, and `bought.status` is an `enum<\"completed\", \"canceled\", \"failed\", \"pending\">`"));
    assert_eq!(
        first.fix,
        "Write `if bought.status == \"completed\"` in place of `match bought.status`, `else if bought.status == \"failed\"` in place of the next case, an `else if` for each case after it but the last, and `else` in place of the last, each with its lines beneath it."
    );
    assert!(first.write.is_none(), "a `match` whose case runs three lines is given no edit: {first:#?}");
    let main = &files.iter().find(|(path, _)| path == "main.pr").expect("main").1;
    let matched = "        match bought.status\n          case completed:\n            offer_ahead = false\n            offer_live = false\n            nav = replace(nav, path(\"done\"))\n          case failed:\n            purchase_failed = true\n          case canceled: purchase_failed = false\n          case pending: purchase_failed = false\n";
    assert!(main.contains(matched), "{main}");
    let fixed = main.replace(
        matched,
        "        if bought.status == \"completed\"\n          offer_ahead = false\n          offer_live = false\n          nav = replace(nav, path(\"done\"))\n        else if bought.status == \"failed\"\n          purchase_failed = true\n        else if bought.status == \"canceled\"\n          purchase_failed = false\n        else\n          purchase_failed = false\n",
    );
    let right: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), if path == "main.pr" { fixed.as_str() } else { text.as_str() })).collect();
    compile_with_tests_in(&right, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// Case 413 chooses the Buy button's words with a `match` beneath the
/// label's `text`, its cases giving the words. A `match` takes a value
/// that may be `none`, and the plan selected is never `none`: it is
/// refused at the plan (`match.subject`), with the choice by `?` and `:`
/// to write as the `text`'s content and no edit. The program written so
/// compiles.
#[test]
fn a_view_match_that_gives_text_compiles_as_a_choice() {
    let (first, after) = followed("413", |text| {
        text.replace(
            "              text class=BuyLabel\n                match selected\n                  \"annual_offer\" -> \"Claim the offer\"\n                  else -> \"Continue\"\n",
            "              text (selected == \"annual_offer\" ? \"Claim the offer\" : \"Continue\") class=BuyLabel\n",
        )
    });
    assert_eq!((first.id, first.fix.as_str()), ("match.subject", "Choose with `?` and `:`: `(selected == \"annual_offer\" ? \"Claim the offer\" : \"Continue\")`."));
    assert!(first.write.is_none(), "{first:#?}");
    after.unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// Case 414 shows two elements beneath one case of a view's `match` on
/// the plan selected, which is never `none`: it is refused at the plan
/// (`match.subject`), with the `if` and `else` to write and no edit, as
/// the case's two elements are not one. The program with an `if` and an
/// `else`, the first's two elements inside a `column`, compiles.
#[test]
fn a_view_match_case_of_two_elements_compiles_as_an_if_over_one() {
    let (first, after) = followed("414", |text| {
        text.replace(
            "              match selected\n                \"annual_offer\"\n                  text \"Claim the offer\" class=BuyLabel\n                  text \"Save on the first year\" class=BuyLabel font-size=\"0.76rem\"\n                else -> text \"Continue\" class=BuyLabel\n",
            "              if selected == \"annual_offer\"\n                column\n                  text \"Claim the offer\" class=BuyLabel\n                  text \"Save on the first year\" class=BuyLabel font-size=\"0.76rem\"\n              else\n                text \"Continue\" class=BuyLabel\n",
        )
    });
    assert_eq!(
        (first.id, first.fix.as_str()),
        ("match.subject", "Write `if selected == \"annual_offer\"` in place of `match selected`, and `else` in place of the next case, each with its lines beneath it.")
    );
    assert!(first.write.is_none(), "{first:#?}");
    after.unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// The cases of an enum written in place are given back. Each whose first
/// refusal carries an edit (071, 436, 441, 442, 445 and 447) compiles with
/// the edit in place. Each whose fix shows what to write (151, 435, 443,
/// 444 and 446) compiles with what it shows written, by hand, where it
/// says.
#[test]
fn each_enum_case_is_given_back_by_its_edit_or_its_fix() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    for number in ["071", "436", "441", "442", "445", "447"] {
        let case = table().into_iter().find(|case| case.number == number).expect("the case");
        let owned = files_of(&case, &stillwater);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let refused = compile(&files).expect_err("the case is refused");
        let first = refused.refusals.first().expect("a refusal");
        let (_, after) = support::run_edit(&files, first, compile).unwrap_or_else(|| panic!("case {number} is given an edit: {first:#?}"));
        after.unwrap_or_else(|refused| panic!("case {number} compiles with its edit in place: {refused:#?}"));
    }
    let plans = "enum<\"annual\", \"monthly\", \"annual_offer\">";
    let shown: [(&str, String, &dyn Fn(&str) -> String); 5] = [
        ("151", "`\"failed\"`".to_string(), &|text: &str| text.replace("bought.status == failed", "bought.status == \"failed\"")),
        ("435", format!("`{plans}`"), &|text: &str| text.replace("enum Plan annual monthly annual_offer\n\n", "").replace("Plan\n", &format!("{plans}\n")).replace("action(Plan)", &format!("action({plans})"))),
        ("443", format!("`{plans}`"), &|text: &str| text.replace("enum<annual, monthly, annual_offer>", plans)),
        ("444", "the second `\"annual\"`".to_string(), &|text: &str| text.replace(", \"annual_offer\", \"annual\">", ", \"annual_offer\">")),
        ("446", format!("`state plan: {plans} = \"annual\"`"), &|text: &str| text.replace("  state plan = \"annual\"", &format!("  state plan: {plans} = \"annual\""))),
    ];
    for (number, said, change) in shown {
        let (first, after) = followed(number, change);
        assert!(first.fix.contains(&said), "case {number}'s fix shows {said}: {first:#?}");
        match after {
            Ok(()) => {}
            // Case 151 renames the state `purchase_failed` in `main` alone,
            // so the test file still names the old state, and only that.
            Err(refused) if number == "151" => {
                assert!(refused.refusals.iter().all(|refusal| refusal.id == "name.unknown" && refusal.file == "main.test"), "{refused:#?}");
            }
            Err(refused) => panic!("case {number} compiles with its fix followed: {refused:#?}"),
        }
    }
}

/// The cases of an attribute's word written wrong are given back. Each
/// whose first refusal carries an edit (350 and 448 to 455: a word written
/// bare, `none` among them, and `phone` for `"tel"`) compiles with the edit
/// in place, and the edit is the one token refused, quoted. Each whose fix
/// shows what to write (186, 270, 310, 311, 456 and 457) compiles with
/// what it shows written, by hand, in place of what was refused.
#[test]
fn each_attribute_case_is_given_back_by_its_edit_or_its_fix() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    let edited = [
        ("350", "\"tel\""),
        ("448", "\"sheet\""),
        ("449", "\"radio\""),
        ("450", "\"email\""),
        ("451", "\"cover\""),
        ("452", "\"dark\""),
        ("453", "\"medium\""),
        ("454", "\"email\""),
        ("455", "\"none\""),
    ];
    for (number, quoted) in edited {
        let case = table().into_iter().find(|case| case.number == number).expect("the case");
        let owned = files_of(&case, &stillwater);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let refused = compile(&files).expect_err("the case is refused");
        let first = refused.refusals.first().expect("a refusal");
        assert_eq!(first.write.as_ref().map(|edit| edit.text.as_str()), Some(quoted), "case {number}'s edit: {first:#?}");
        let (_, after) = support::run_edit(&files, first, compile).unwrap_or_else(|| panic!("case {number} is given an edit: {first:#?}"));
        after.unwrap_or_else(|refused| panic!("case {number} compiles with its edit in place: {refused:#?}"));
    }
    let shown: [(&str, &str, &str); 6] = [
        ("186", "fit=crop", "fit=\"cover\""),
        ("270", "presentation=modal", "presentation=\"push\""),
        ("310", "type=date", "type=\"text\""),
        ("311", "type=emailAddress", "type=\"text\""),
        ("456", "presentation=\"modal\"", "presentation=\"push\""),
        ("457", "presentation=sheet ", "presentation=\"sheet\" "),
    ];
    for (number, wrong, said) in shown {
        let (first, after) = followed(number, |text: &str| text.replace(wrong, said));
        assert!(first.write.is_none(), "case {number} is given no edit: {first:#?}");
        assert!(first.fix.contains(&format!("`{}`", said.trim_end())), "case {number}'s fix shows {said}: {first:#?}");
        after.unwrap_or_else(|refused| panic!("case {number} compiles with its fix followed: {refused:#?}"));
    }
}

/// The cases of a look's value written in a form it does not take are
/// given back by their edit: a keyword, a token and a percent written bare
/// (458, 459, 460) by the edit that quotes the one value refused, and a
/// weight's word (461) by the edit to its number. Each compiles with the
/// edit in place, and the program it gives is Stillwater's own.
#[test]
fn each_look_case_is_given_back_by_its_edit() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    let edited = [("458", "\"center\""), ("459", "\"ink\""), ("460", "\"100%\""), ("461", "700")];
    for (number, written) in edited {
        let case = table().into_iter().find(|case| case.number == number).expect("the case");
        let owned = files_of(&case, &stillwater);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let refused = compile(&files).expect_err("the case is refused");
        let first = refused.refusals.first().expect("a refusal");
        assert_eq!(first.write.as_ref().map(|edit| edit.text.as_str()), Some(written), "case {number}'s edit: {first:#?}");
        let (given, after) = support::run_edit(&files, first, compile).unwrap_or_else(|| panic!("case {number} is given an edit: {first:#?}"));
        after.unwrap_or_else(|refused| panic!("case {number} compiles with its edit in place: {refused:#?}"));
        for (path, text) in &given {
            let own = stillwater.iter().find(|(own, _)| own == path).map(|(_, text)| text.as_str());
            assert_eq!(own, Some(text.as_str()), "case {number}: `{path}` with the edit in place is Stillwater's");
        }
    }
}

/// The cases of an old option form are given back by their edits, each
/// put in place in turn, the first refusal's each time, until the program
/// compiles: `string?` (474), an option compared with `"free"` written
/// alone (478), cases written with no `case` (480, two edits) and a case
/// with `=>` before its lines (561) give Stillwater's own program; `who.plan
/// ?? "free"` (475) gives a program that compiles, its `match` in place of
/// the `??`.
#[test]
fn each_option_case_is_given_back_by_its_edits() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    for (number, edits, own) in [
        ("474", 1, true),
        ("475", 1, false),
        ("478", 1, true),
        ("480", 2, true),
        ("561", 1, true),
        ("766", 1, false),
        ("767", 1, true),
        ("768", 1, false),
        ("769", 1, false),
        ("771", 1, false),
    ] {
        let case = table().into_iter().find(|case| case.number == number).expect("the case");
        let mut owned = files_of(&case, &stillwater);
        for _ in 0..edits {
            let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let refused = compile(&files).expect_err("the case is refused");
            let first = refused.refusals.first().expect("a refusal");
            let (given, _) = support::run_edit(&files, first, compile).unwrap_or_else(|| panic!("case {number} is given an edit: {first:#?}"));
            owned = given;
        }
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        compile(&files).unwrap_or_else(|refused| panic!("case {number} compiles with its {edits} edits in place: {refused:#?}"));
        if own {
            for (path, text) in &owned {
                let stillwater_s = stillwater.iter().find(|(name, _)| name == path).map(|(_, text)| text.as_str());
                assert_eq!(stillwater_s, Some(text.as_str()), "case {number}: `{path}` with its edits in place is Stillwater's");
            }
        }
    }
}

/// Case 509 writes a frame's curve bare, `animation-timing-function=ease-out`.
/// It is refused (`value.unquoted`) with the fix that shows the curve in
/// quotes, and the program with that fix followed by hand compiles. The
/// edit it carries gives that same program.
#[test]
fn a_frames_bare_curve_is_given_back_by_its_edit() {
    let quoted = |text: &str| text.replace("animation-timing-function=ease-out", "animation-timing-function=\"ease-out\"");
    let (first, after) = followed("509", quoted);
    assert_eq!((first.id, first.fix.as_str()), ("value.unquoted", "Write `animation-timing-function=\"ease-out\"`."), "{first:#?}");
    after.unwrap_or_else(|refused| panic!("case 509 compiles with its fix followed: {refused:#?}"));
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let compile = |files: &[(&str, &str)]| compile_with_tests_in(files, assets, &[], "main", &HEADER).map(|_| ());
    let case = table().into_iter().find(|case| case.number == "509").expect("case 509");
    let owned = files_of(&case, &stillwater);
    let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let (given, after) = support::run_edit(&files, &first, compile).unwrap_or_else(|| panic!("case 509 is given an edit: {first:#?}"));
    after.unwrap_or_else(|refused| panic!("case 509 compiles with its edit in place: {refused:#?}"));
    for ((path, text), (_, wrong)) in given.iter().zip(&owned) {
        let by_hand = if path == "done.pr" { quoted(wrong) } else { wrong.clone() };
        assert_eq!(text, &by_hand, "case 509: `{path}` with the edit in place is the program written by hand");
    }
}

/// Case 750 reads `product.trial_days` on `nux/store`'s `Product`. Its
/// refusal teaches the introductory offer fields to read for a free trial,
/// and replacing the read with those fields compiles.
#[test]
fn product_trial_days_fix_names_offer_fields_and_compiles() {
    let (first, after) = followed("750", |text| {
        text.replace(
            "      match product.trial_days\n        case some(days)\n          text `${days} days free` id=\"trial\"\n        case none\n",
            "      if product.offer_eligible == some(true) and product.offer == some(\"free_trial\") and product.offer_period == some(\"week\") and product.offer_units == some(1) and product.offer_periods == some(1)\n        text \"7 days free\" id=\"trial\"\n",
        )
    });
    assert_eq!(first.id, "shape.unknown_field");
    for part in [
        "offer == some(\"free_trial\")",
        "offer_period",
        "offer_units",
        "offer_periods",
        "offer_eligible == some(true)",
        "\"week\"",
    ] {
        assert!(first.fix.contains(part), "fix teaches `{part}`: {first:#?}");
    }
    after.unwrap_or_else(|refused| panic!("the fixed program compiles: {refused:#?}"));
}

/// Collects every file path under `dir`, relative to `base`, with `/` separators.
fn files_under(base: &Path, dir: &Path, out: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display())) {
        let entry = entry.expect("an entry");
        let path = entry.path();
        if entry.file_type().expect("an entry type").is_dir() {
            files_under(base, &path, out);
        } else {
            let rel = path.strip_prefix(base).expect("relative to base");
            let parts: Vec<&str> = rel.iter().map(|part| part.to_str().expect("UTF-8 path")).collect();
            out.push(parts.join("/"));
        }
    }
}

/// Each folder case lives under `cases/<number>-<slug>/` with `case.tsv`,
/// `answer.txt`, and `.pr` files that change Stillwater; each legacy row
/// in `cases.tsv` owns its flat `.pr` files in `cases/` (and needs no
/// `answer.txt` until converted). Every flat file belongs to a legacy row,
/// no case number is repeated across folders and legacy rows, and
/// Stillwater itself compiles as the cases are compiled.
#[test]
fn each_case_is_stillwater_changed() {
    let stillwater = stillwater();
    let assets = support::corpus_assets();
    let files: Vec<(&str, &str)> = stillwater.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    compile_with_tests_in(&files, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{refused:#?}"));
    let cases = table();
    assert!(!cases.is_empty(), "the corpus has cases");
    let mut seen_numbers = BTreeSet::new();
    let mut expected_legacy_files = Vec::new();
    let root = cases_dir();
    for case in &cases {
        assert!(seen_numbers.insert(case.number.clone()), "duplicate case number {}", case.number);
        let wrong = files_of(case, &stillwater);
        for file in case.files() {
            let own = stillwater.iter().find(|(path, _)| *path == format!("{file}.pr")).map(|(_, text)| text);
            let changed = wrong.iter().find(|(path, _)| *path == format!("{file}.pr")).map(|(_, text)| text);
            assert_ne!(own, changed, "{} {}: `{file}` is Stillwater's unchanged", case.number, case.slug);
        }
        if case.legacy {
            expected_legacy_files.extend(case.names());
            continue;
        }
        let folder = root.join(case.folder());
        let mut expected: Vec<String> = case.names().collect();
        // `answer.txt` is verified (and required) by `primer-folder`'s `stillwater`
        // test; allow a newly converted case folder before the keeper writes it.
        if folder.join("answer.txt").is_file() {
            expected.push("answer.txt".to_string());
        }
        expected.push("case.tsv".to_string());
        expected.sort();
        let mut found = Vec::new();
        files_under(&folder, &folder, &mut found);
        found.sort();
        assert_eq!(expected, found, "{} {}: files in `{}`", case.number, case.slug, case.folder());
    }
    let mut found_legacy_files = Vec::new();
    for entry in fs::read_dir(&root).expect("the cases") {
        let entry = entry.expect("a case");
        let name = entry.file_name().into_string().expect("a UTF-8 name");
        if entry.file_type().expect("a case's type").is_dir() {
            if name.contains('.') {
                files_under(&root, &entry.path(), &mut found_legacy_files);
            }
        } else {
            found_legacy_files.push(name);
        }
    }
    expected_legacy_files.sort();
    found_legacy_files.sort();
    assert_eq!(expected_legacy_files, found_legacy_files, "legacy rows in `cases.tsv` and flat files in `cases/`");
}
