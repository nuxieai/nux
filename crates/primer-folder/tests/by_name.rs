//! Drawings handed in by name: the six icon sets kept as small files
//! ([`set_files`]), and a folder compiled with only the drawings its
//! `symbol`s name ([`symbols_named`], [`by_name`]) gives what it gives
//! with every drawing of the six sets, as `nux check` hands them in.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::PathBuf;

use primer_compile::words::SYMBOL_SETS;
use primer_compile::{Drawing, Header, symbols_named};
use primer_folder::{ByName, Compiled, Folder, ROOT, by_name, compile, drawing_of_line, drawings_of_set, set_file, set_files, shard_file, shards_of};

const HEADER: Header<'static> = Header { app: "app", experience: "stillwater", version: 1 };

/// Stillwater's files.
const STILLWATER: [&str; 6] = ["main", "paywall", "plan-card", "screens", "done", "main.test"];

/// The crates' folder.
fn crates() -> PathBuf {
    let crate_dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").to_path_buf()
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Each of the six sets by its name, with its file as `nux check` reads
/// it (`nux-cli/symbols/`).
fn sets() -> Vec<(&'static str, String)> {
    SYMBOL_SETS.iter().map(|set| (*set, read(crates().join(format!("nux-cli/symbols/{set}.tsv"))))).collect()
}

/// The name a set's line gives its drawing: its first field.
fn name_of(line: &str) -> &str {
    line.split('\t').next().unwrap_or_default()
}

/// Each set kept as files is its file whole, and a file for each first
/// character of its names holding exactly the lines of those names, in
/// the order of the set's file, unchanged; every line is in the file of
/// its name. And a drawing is found by its name in its file: for a sample
/// of each set's names (every 97th line, and the first and last line of
/// each file), [`by_name`] finds the drawing the set's own line gives,
/// and no set is handed in whole. Oracle: the sets' files `nux check`
/// reads.
#[test]
fn each_set_is_kept_as_files_that_find_a_drawing_by_its_name() {
    for (set, text) in sets() {
        let files = set_files(set, &text);
        assert_eq!(files.first(), Some(&(set_file(set), text.clone())), "{set}: the whole file first, as it is");
        let shards = files.get(1..).unwrap_or_default();
        assert!(shards.len() > 10, "{set}: split into {} files", shards.len());
        for (path, lines) in shards {
            let first = path.strip_prefix(&format!("{set}/")).and_then(|rest| rest.strip_suffix(".tsv")).unwrap_or_else(|| panic!("{set}: {path}"));
            assert!(lines.lines().all(|line| name_of(line).starts_with(first)), "{set}: {path} holds a line of another first character");
        }
        // Every line is in its name's file, in the file's order.
        let mut shard_lines: Vec<&str> = shards.iter().flat_map(|(_, lines)| lines.lines()).collect();
        let mut keyed: Vec<&str> = text.lines().filter(|line| shard_file(set, name_of(line)).is_some()).collect();
        assert_eq!(keyed.len(), text.lines().count(), "{set}: every name starts with a letter or a digit");
        shard_lines.sort_unstable();
        keyed.sort_unstable();
        assert_eq!(shard_lines, keyed, "{set}: the files hold every line once");
        for (path, lines) in shards {
            let in_order: Vec<&str> = text.lines().filter(|line| shard_file(set, name_of(line)).as_ref() == Some(path)).collect();
            assert_eq!(lines.lines().collect::<Vec<_>>(), in_order, "{set}: {path} keeps the file's order");
        }

        let held: Vec<(&str, &str)> = shards.iter().map(|(path, lines)| (path.as_str(), lines.as_str())).collect();
        let lines: Vec<&str> = text.lines().collect();
        let mut sample: Vec<&str> = lines.iter().step_by(97).copied().collect();
        sample.extend(shards.iter().flat_map(|(_, lines)| [lines.lines().next(), lines.lines().last()]).flatten());
        for line in sample {
            let named = vec![(set, name_of(line).to_owned())];
            let found = by_name(&named, &held);
            let drawing = drawing_of_line(set, line).unwrap_or_else(|wrong| panic!("{wrong}"));
            assert_eq!(found, ByName { drawings: vec![drawing], whole: Vec::new() }, "{set}: {}", name_of(line));
        }
    }
}

/// What a host hands in for `files` by name, read from the files `sets`
/// are kept as: the drawings [`by_name`] finds in the files of
/// [`shards_of`], and every drawing of each set it hands in whole.
fn handed_by_name<'a>(files: &[(&str, &str)], kept: &'a [(String, String)]) -> (Vec<Drawing<'a>>, ByName<'a>) {
    let named = symbols_named(files);
    let wanted = shards_of(&named);
    let shards: Vec<(&str, &str)> = kept.iter().filter(|(path, _)| wanted.contains(path)).map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let found = by_name(&named, &shards);
    let mut drawings = found.drawings.clone();
    for set in &found.whole {
        let (_, text) = kept.iter().find(|(path, _)| *path == set_file(set)).expect("the set's whole file");
        drawings.extend(drawings_of_set(set, text));
    }
    (drawings, found)
}

/// What a compile said: the compiler's text form of what it refused, or
/// everything it built.
#[derive(Debug, PartialEq)]
enum Said {
    Refused(String),
    Built { plan: Vec<u8>, server: Option<Vec<u8>>, rest: String },
}

fn said(files: &[(&str, &str)], drawings: &[Drawing<'_>]) -> Said {
    match compile(&Folder { root: ROOT, header: HEADER, files, assets: &[], drawings }) {
        Compiled::Refused(refused) => Said::Refused(refused.text(files)),
        Compiled::Built(built) => Said::Built {
            rest: format!("{:?} {:?} {:?} {:?}", built.scene_assets, built.warnings, built.tests, built.names),
            plan: built.plan,
            server: built.server,
        },
    }
}

/// Stillwater with `done.pr`'s view changed by `change`.
fn stillwater_with(change: impl Fn(&str) -> String) -> Vec<(String, String)> {
    let at = crates().join("primer-compile/fixtures/stillwater");
    STILLWATER
        .iter()
        .map(|file| {
            let text = read(at.join(format!("{file}.pr")));
            let text = if *file == "done" { change(&text) } else { text };
            (format!("{file}.pr"), text)
        })
        .collect()
}

/// Stillwater with each of `icons` drawn at the top of the done screen.
fn with_icons(icons: &[&str]) -> Vec<(String, String)> {
    stillwater_with(|done| {
        let drawn: String = icons.iter().map(|icon| format!("      symbol \"{icon}\"\n")).collect();
        let first = "      text \"Welcome to Stillwater Pro.\"\n";
        let changed = done.replacen(first, &format!("{drawn}{first}"), 1);
        assert_ne!(changed, done, "the done screen has a column");
        changed
    })
}

/// A case of the mistake corpus: Stillwater with the case's files in
/// place of its own.
fn corpus_case(number: &str, slug: &str, own: &str) -> Vec<(String, String)> {
    let case_dir = crates().join(format!("primer-compile/fixtures/mistakes/cases/{number}-{slug}"));
    let mut files = stillwater_with(str::to_owned);
    for file in own.split('+') {
        let path = format!("{file}.pr");
        let wrong = read(case_dir.join(&path));
        match files.iter_mut().find(|(at, _)| *at == path) {
            Some((_, text)) => *text = wrong,
            None => files.push((path, wrong)),
        }
    }
    files
}

/// Folders whose `symbol`s name icons of every set, by bare names, inside
/// a button, beneath a use, misspelled, of a set that is none of the
/// six, with no name after the set, with a name no file of its set
/// holds, and near no name of its set, each compiled with the drawings handed in by name, give what
/// they give with every drawing of the six sets: what they build, byte
/// for byte, or what they refuse, word for word, the nearest name of a
/// misspelled one among them. The clean folder hands in only its
/// drawings, and no set whole. Oracle: compiling with every drawing of
/// the six sets, as `nux check` does.
#[test]
fn a_folder_compiles_by_name_as_with_every_drawing() {
    let sets = sets();
    let every: Vec<Drawing<'_>> = sets.iter().flat_map(|(set, text)| drawings_of_set(set, text)).collect();
    let kept: Vec<(String, String)> = sets.iter().flat_map(|(set, text)| set_files(set, text)).collect();

    let clean = ["close", "chevron-right", "tabler:x", "material-symbols:home", "ph:heart", "heroicons:star", "solar:sun-bold", "lucide:x"];
    let in_a_button = stillwater_with(|done| {
        let changed = done.replacen(
            "      button id=\"close\" press=close\n        text \"Start listening\"\n",
            "      button id=\"close\" press=close label=\"Start listening\"\n        symbol \"tabler:arrow-right\"\n",
            1,
        );
        assert_ne!(changed, done, "the done screen has its button");
        changed
    });
    let folders: Vec<(&str, Vec<(String, String)>)> = vec![
        ("every set", with_icons(&clean)),
        ("in a button", in_a_button),
        ("misspelled in a set", with_icons(&["close", "lucide:hous"])),
        ("near nothing in its set", with_icons(&["lucide:xx"])),
        ("misspelled in two sets", with_icons(&["material-symbols:hom", "tabler:arrow-rigth", "ph:heart"])),
        ("a name no file holds", with_icons(&["lucide:Home"])),
        ("no name after the set", with_icons(&["lucide:"])),
        ("a set that is none of the six", with_icons(&["feather:x"])),
        ("not a bare name", with_icons(&["clos"])),
        ("159", corpus_case("159", "component-children", "screens")),
        ("176", corpus_case("176", "symbol-for-a-mark", "done")),
        ("194", corpus_case("194", "symbol-by-a-material-name", "done")),
        ("195", corpus_case("195", "symbol-of-another-set", "done")),
        ("329", corpus_case("329", "symbol-max-width-percent", "done")),
    ];
    for (what, owned) in &folders {
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let (drawings, found) = handed_by_name(&files, &kept);
        let by_name = said(&files, &drawings);
        assert_eq!(by_name, said(&files, &every), "{what}");
        match *what {
            "every set" => {
                assert!(matches!(by_name, Said::Built { .. }), "{what}: {by_name:?}");
                assert_eq!((found.drawings.len(), found.whole.len()), (clean.len() - 1, 0), "{what}: `close` is `lucide:x`");
            }
            "in a button" => assert!(matches!(by_name, Said::Built { .. }), "{what}: {by_name:?}"),
            "misspelled in a set" => {
                assert_eq!(found.whole, ["lucide"], "{what}");
                assert!(matches!(&by_name, Said::Refused(text) if text.contains("The set `lucide` has no icon `hous`. The nearest is `house`.")), "{what}: {by_name:?}");
            }
            "misspelled in two sets" => {
                assert_eq!(found.whole, ["material-symbols", "tabler"], "{what}");
                assert!(found.drawings.iter().all(|drawing| drawing.set == "ph"), "{what}");
            }
            "near nothing in its set" | "a name no file holds" | "no name after the set" => assert_eq!(found.whole, ["lucide"], "{what}"),
            "a set that is none of the six" | "not a bare name" => assert_eq!(found, ByName { drawings: Vec::new(), whole: Vec::new() }, "{what}"),
            _ => {}
        }
    }
}
