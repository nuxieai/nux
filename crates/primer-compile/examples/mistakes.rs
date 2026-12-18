//! Writes what the compiler says to each case of the mistake corpus
//! (`fixtures/mistakes`, read by `tests/mistakes.rs`), in full and as its
//! text form, into each case folder's `answer.txt`
//! (`fixtures/mistakes/cases/<number>-<slug>/answer.txt`), so a change to
//! what it says shows in review; `primer-folder`'s tests hold a folder's
//! compile to those files. Each case is compiled beside the folder's other
//! files that `fixtures/mistakes/assets.tsv` lists. From the repository's
//! root:
//!
//! ```text
//! bash tools/nuxie-editor/scripts/bazel.sh run -p primer-compile --example mistakes
//! ```
//!
//! It also writes the answer columns of each case folder's `case.tsv` as
//! the compiler gives them now (`refused`, the first refusal's id, start
//! and end; or `compiles`), keeping the row's other columns and any notes,
//! and prints them. Legacy rows still waiting in `fixtures/mistakes/cases.tsv`
//! have their answer columns updated in place (and get `answer.txt` once
//! converted into folders). Last it says how many cases' first refusal is a
//! form from another language (an id under `foreign.`), how many of those
//! carry an edit, and for how many putting the edit in place makes the case
//! compile; and the same three counts over every case's first refusal, of
//! any kind.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use primer_compile::refusals::Edit;
use primer_compile::{Asset, AssetKind, Header, compile_with_tests_in};

const HEADER: Header<'static> = Header { app: "app", experience: "stillwater", version: 1 };

/// Stillwater's files, the root first and its test file last.
const FILES: [&str; 6] = ["main", "paywall", "plan-card", "screens", "done", "main.test"];

/// `text` with `edit` put in place.
fn with_edit(text: &str, edit: &Edit) -> String {
    let offset = |line: u32, column: u32| -> usize {
        let before: usize = text.split_inclusive('\n').take((line as usize).saturating_sub(1)).map(str::len).sum();
        let rest = text.get(before..).unwrap_or_default().split('\n').next().unwrap_or_default();
        before + rest.char_indices().nth((column as usize).saturating_sub(1)).map_or(rest.len(), |(at, _)| at)
    };
    let (start, end) = (offset(edit.at.start.line, edit.at.start.column), offset(edit.at.end.line, edit.at.end.column));
    format!("{}{}{}", &text[..start], edit.text, &text[end..])
}

/// Writes `contents` to `path` only when the file is missing or its bytes differ.
fn write_if_changed(path: &Path, contents: &str) -> bool {
    if fs::read(path).ok().as_deref() == Some(contents.as_bytes()) {
        return false;
    }
    fs::write(path, contents).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    true
}

#[derive(Default)]
struct Tallies {
    foreign: (usize, usize, usize),
    all: (usize, usize, usize),
    own_fix: usize,
}

fn evaluate_case(
    number: &str,
    slug: &str,
    own: &str,
    owned: &[(String, String)],
    assets: &[Asset<'_>],
    tallies: &mut Tallies,
) -> (String, String) {
    let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let mut answer_file = format!("== {number} {slug} ({own})\n\n");
    let answer = match compile_with_tests_in(&files, assets, &[], "main", &HEADER) {
        Ok(_) => {
            answer_file.push_str("compiles\n");
            "compiles".to_string()
        }
        Err(refused) => {
            answer_file.push_str(&refused.text(&files));
            let first = refused.refusals.first().unwrap_or_else(|| panic!("a refusal, not only faults of the compiler's own: {refused:#?}"));
            let is_foreign = first.id.starts_with("foreign.");
            tallies.all.0 += 1;
            if !first.general() {
                tallies.own_fix += 1;
            }
            if is_foreign {
                tallies.foreign.0 += 1;
            }
            if let Some(edit) = &first.write {
                tallies.all.1 += 1;
                if is_foreign {
                    tallies.foreign.1 += 1;
                }
                let fixed: Vec<(String, String)> = files
                    .iter()
                    .map(|(path, text)| (path.to_string(), if path.strip_suffix(".pr") == Some(first.file.as_str()) { with_edit(text, edit) } else { text.to_string() }))
                    .collect();
                let fixed: Vec<(&str, &str)> = fixed.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
                match compile_with_tests_in(&fixed, assets, &[], "main", &HEADER) {
                    Ok(_) => {
                        tallies.all.2 += 1;
                        if is_foreign {
                            tallies.foreign.2 += 1;
                        }
                    }
                    Err(again) => {
                        let next = again.refusals.first().map_or("only faults", |refusal| refusal.id);
                        eprintln!("{number} {slug}: refused once its edit is in place, first with {next}");
                    }
                }
            }
            let (start, end) = (first.at.start, first.at.end);
            format!("refused\t{}\t{}:{}\t{}:{}", first.id, start.line, start.column, end.line, end.column)
        }
    };
    (answer, answer_file)
}

fn main() {
    let root = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    let read = |path: PathBuf| fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let stillwater: Vec<(String, String)> =
        FILES.iter().map(|file| (format!("{file}.pr"), read(root.join(format!("fixtures/stillwater/{file}.pr"))))).collect();
    // The files every case's folder holds beside its `.pr` files.
    let listed = read(root.join("fixtures/mistakes/assets.tsv"));
    let assets: Vec<Asset<'_>> = listed
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            let number = |at: usize| cells.get(at).and_then(|cell| cell.parse::<u64>().ok()).unwrap_or_else(|| panic!("a short row: {line}"));
            let size = |at: usize| u32::try_from(number(at)).unwrap_or_else(|_| panic!("a size past 32 bits: {line}"));
            let kind = match cells.get(1).copied() {
                Some("picture") => AssetKind::Picture { width: size(3), height: size(4) },
                Some("font") => AssetKind::Font,
                Some("video") => AssetKind::Video { width: size(3), height: size(4) },
                Some("other") => AssetKind::Other,
                _ => panic!("a kind that is none of the three: {line}"),
            };
            Asset { path: cells[0], kind, bytes: number(2) }
        })
        .collect();

    let cases_dir = root.join("fixtures/mistakes/cases");
    // Per-case folders are directories without `.` (plain files and dotted
    // directories belong to legacy rows in `cases.tsv`).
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

    let mut tallies = Tallies::default();
    let mut written_answers = 0usize;
    let mut written_rows = 0usize;

    for dir_name in dirs {
        let case_dir = cases_dir.join(&dir_name);
        let row_path = case_dir.join("case.tsv");
        let table = read(row_path.clone());
        let mut updated_row = String::new();
        let mut seen = false;
        for line in table.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                updated_row.push_str(line);
                updated_row.push('\n');
                continue;
            }
            assert!(!seen, "{}: expected one case row", row_path.display());
            seen = true;
            let cells: Vec<&str> = line.split('\t').collect();
            let [number, slug, file, habit, meant, ..] = cells.as_slice() else { panic!("{}: a short row: {line}", row_path.display()) };
            assert_eq!(format!("{number}-{slug}"), dir_name, "{}: folder name must match `<number>-<slug>`", row_path.display());
            let mut owned: Vec<(String, String)> = stillwater.clone();
            let mut own = Vec::new();
            for file in file.split('+') {
                let path = format!("{file}.pr");
                let wrong = read(case_dir.join(&path));
                match owned.iter_mut().find(|(at, _)| *at == path) {
                    Some((_, text)) => *text = wrong,
                    None => owned.push((path.clone(), wrong)),
                }
                own.push(path);
            }
            let own = own.join(", ");
            let (answer, answer_file) = evaluate_case(number, slug, &own, &owned, &assets, &mut tallies);
            println!("{number}\t{slug}\t{answer}");
            let _ = writeln!(updated_row, "{number}\t{slug}\t{file}\t{habit}\t{meant}\t{answer}");
            if write_if_changed(&case_dir.join("answer.txt"), &answer_file) {
                written_answers += 1;
            }
        }
        assert!(seen, "{}: missing case row", row_path.display());
        if write_if_changed(&row_path, &updated_row) {
            written_rows += 1;
        }
    }

    // Also update answer columns for any legacy rows still in `cases.tsv`.
    let legacy_table_path = root.join("fixtures/mistakes/cases.tsv");
    if legacy_table_path.is_file() {
        let table = read(legacy_table_path.clone());
        let mut updated_table = String::new();
        for line in table.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                updated_table.push_str(line);
                updated_table.push('\n');
                continue;
            }
            let cells: Vec<&str> = line.split('\t').collect();
            let [number, slug, file, habit, meant, ..] = cells.as_slice() else { panic!("{}: a short row: {line}", legacy_table_path.display()) };
            let mut owned: Vec<(String, String)> = stillwater.clone();
            let mut own = Vec::new();
            for file in file.split('+') {
                let path = format!("{file}.pr");
                let wrong = read(cases_dir.join(format!("{number}-{slug}.{path}")));
                match owned.iter_mut().find(|(at, _)| *at == path) {
                    Some((_, text)) => *text = wrong,
                    None => owned.push((path.clone(), wrong)),
                }
                own.push(path);
            }
            let own = own.join(", ");
            let (answer, _) = evaluate_case(number, slug, &own, &owned, &assets, &mut tallies);
            println!("{number}\t{slug}\t{answer}");
            let _ = writeln!(updated_table, "{number}\t{slug}\t{file}\t{habit}\t{meant}\t{answer}");
        }
        if write_if_changed(&legacy_table_path, &updated_table) {
            written_rows += 1;
        }
    }

    eprintln!("updated {written_answers} answer.txt and {written_rows} case row file(s) under {}", cases_dir.display());
    eprintln!(
        "first refusal a form from another language: {}; with an edit: {}; compiling once the edit is in place: {}",
        tallies.foreign.0, tallies.foreign.1, tallies.foreign.2
    );
    eprintln!(
        "first refusal of any kind: {}; with an edit: {}; compiling once the edit is in place: {}",
        tallies.all.0, tallies.all.1, tallies.all.2
    );
    eprintln!("first refusal with a fix of its own: {}", tallies.own_fix);
}
