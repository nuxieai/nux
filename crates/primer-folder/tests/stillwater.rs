//! Folders compiled through [`primer_folder::compile`], held to the
//! compiler's own entries and its own recorded answers.
//!
//! Stillwater and the connector (`primer-compile/fixtures`) build what
//! `check_in`, then `emit_with_warnings` and `emit_with_scene`, write of
//! them: the plan and the server program come back through their bytes as
//! the same plans, the views open with the plan to the engine's records,
//! and the tests, the names and the warnings are the same; their tests
//! pass. Every case
//! of the mistake corpus is said, with the compiler's text form, exactly
//! as its `fixtures/mistakes/cases/<number>-<slug>/answer.txt` records it,
//! which the compiler's own `mistakes` example writes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use primer_compile::{Asset, AssetKind, Header, check_in, emit_with_scene, emit_with_warnings};
use primer_folder::{Built, Compiled, Folder, ROOT, compile};
use primer_plan::{Place, Plan, PlanKind, Provides, Start, Tables, decode_plan, encode_plan};

const HEADER: Header<'static> = Header { app: "app", experience: "stillwater", version: 1 };

/// Stillwater's files, in the order the `mistakes` example hands them in:
/// the root first and its test file last.
const STILLWATER: [&str; 6] = ["main", "paywall", "plan-card", "screens", "done", "main.test"];

/// The compiler's fixtures, beside this crate.
fn fixtures() -> PathBuf {
    let crate_dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").join("primer-compile/fixtures")
}

fn read(path: PathBuf) -> String {
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every `.pr` file of the fixture folder `name`, by its path in the
/// folder, in the order of the paths.
fn folder(name: &str) -> Vec<(String, String)> {
    let at = fixtures().join(name);
    let mut files: Vec<(String, String)> = fs::read_dir(&at)
        .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|path| path.ends_with(".pr"))
        .map(|path| (path.clone(), read(at.join(&path))))
        .collect();
    files.sort();
    files
}

/// The host a plan was loaded for: its features, every extern it names,
/// and the server for a server program.
fn provides(t: &Tables) -> Provides {
    let features = t.features.iter().map(|row| t.string(row.name).unwrap_or_default().to_owned());
    let externs = t.externs.iter().map(|row| (t.string(row.name).unwrap_or_default().to_owned(), row.place));
    let provides = Provides::new(features).performing(externs);
    if t.header.kind == PlanKind::Server { provides.on_server() } else { provides }
}

/// Holds `bytes` to `plan`: decoded and loaded again, they are the same
/// plan, and they are its bytes.
fn same_plan(what: &str, bytes: &[u8], plan: &Plan) {
    let tables = decode_plan(bytes).unwrap_or_else(|error| panic!("{what}: {error}"));
    let again = Plan::load(tables, &provides(plan.tables())).unwrap_or_else(|error| panic!("{what}: {error:?}"));
    assert!(again == *plan, "{what}: the same plan");
    assert_eq!(encode_plan(plan.tables()).as_deref(), Ok(bytes), "{what}: its bytes");
}

fn built(what: &str, files: &[(&str, &str)]) -> Built {
    match compile(&Folder { root: ROOT, header: HEADER, files, assets: &[], drawings: &[] }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{what}: {}", refused.text(files)),
    }
}

/// Stillwater, and the connector, whose sends have steps: what the folder
/// builds is what the compiler's own entries write of it, and its tests
/// pass. Oracle: `check_in`, `emit_with_warnings` and `emit_with_scene`.
#[test]
fn a_folder_builds_what_the_compiler_writes_of_it() {
    for name in ["stillwater", "connector"] {
        let owned = folder(name);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let built = built(name, &files);

        let program = check_in(&files, &[], &[], ROOT).unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&files)));
        let (written, warnings) = emit_with_warnings(&program, &files, &HEADER);
        let (plan, server, tests, names) = written.unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&files)));
        let (_, _, scene) = emit_with_scene(&program, &HEADER).unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&files)));

        same_plan(&format!("{name}'s plan"), &built.plan, &plan);
        match (&built.server, &server) {
            (Some(bytes), Some(server)) => same_plan(&format!("{name}'s server program"), bytes, server),
            (None, None) => assert_ne!(name, "connector", "the connector's sends have steps"),
            (built, written) => panic!("{name}: a server program built {:?}, written {:?}", built.is_some(), written.is_some()),
        }
        assert!(scene.file.is_empty(), "{name}: wholly command-made build emits zero .riv scene bytes");
        assert_eq!(built.scene_assets, scene.assets, "{name}");
        assert_eq!(built.tests, tests, "{name}");
        assert_eq!(built.names, names, "{name}");
        assert_eq!(built.warnings, warnings, "{name}");
        assert!(!built.tests.is_empty(), "{name}: emits compiled tests");
    }
}

/// What starts each plan on an event, read from its bytes: Stillwater's
/// one entry, `on onboarding_completed`, and the connector's,
/// `on offer_requested`, each an event its source declares `client`.
/// Oracle: the two sources' `event client` and `on` lines.
#[test]
fn a_plan_starts_on_the_events_its_source_names() {
    for (name, event) in [("stillwater", "onboarding_completed"), ("connector", "offer_requested")] {
        let owned = folder(name);
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let tables = decode_plan(&built(name, &files).plan).expect("the plan's bytes decode");
        assert_eq!(tables.starts(), [Start { place: Place::Client, event }], "{name}");
    }
}

/// What Stillwater's plan says a run can draw: each `component` of its
/// files but the root, `Stillwater`, which draws nothing of its own; and
/// each route with the component its root's view shows for it, in the
/// order `routes nav` writes them. `PlanCard` is drawn only inside the
/// paywall, so no route shows it. Oracle: the `component` lines of the
/// five files, and `main.pr`'s `routes` and `view`.
#[test]
fn a_plan_names_its_components_and_the_one_each_route_shows() {
    let owned = folder("stillwater");
    let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let built = built("stillwater", &files);
    let mut components = built.components();
    components.sort_unstable();
    assert_eq!(components, ["Done", "Offer", "Paywall", "PlanCard", "Thanks"]);
    assert_eq!(built.pages(), [("paywall", "Paywall"), ("offer", "Offer"), ("thanks", "Thanks"), ("done", "Done")]);
}

/// The rows of the corpus's other files (`assets.tsv`).
fn corpus_assets(listed: &str) -> Vec<Asset<'_>> {
    listed
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            let number = |at: usize| cells.get(at).and_then(|cell| cell.parse::<u64>().ok()).unwrap_or_else(|| panic!("a short row: {line}"));
            let size = |at: usize| u32::try_from(number(at)).expect("a size in 32 bits");
            let kind = match cells[1] {
                "picture" => AssetKind::Picture { width: size(3), height: size(4) },
                "font" => AssetKind::Font,
                "video" => AssetKind::Video { width: size(3), height: size(4) },
                "other" => AssetKind::Other,
                _ => panic!("a kind that is none of the three: {line}"),
            };
            Asset { path: cells[0], kind, bytes: number(2) }
        })
        .collect()
}

/// Each case of the mistake corpus, compiled through the folder beside
/// the corpus's other files, is said exactly as its case folder's
/// `answer.txt` says it: the heading `== NNN slug (files)`, an empty line,
/// and the compiler's text form of what it refused, or `compiles`. Also
/// fails when a case lacks `answer.txt` or an entry in `cases/` lacks a
/// case. Oracle: the committed per-case answers, written by the compiler's
/// own `mistakes` example.
#[test]
fn every_case_of_the_mistake_corpus_is_said_as_its_answers_record() {
    let mistakes = fixtures().join("mistakes");
    let stillwater: Vec<(String, String)> =
        STILLWATER.iter().map(|file| (format!("{file}.pr"), read(fixtures().join(format!("stillwater/{file}.pr"))))).collect();
    let listed = read(mistakes.join("assets.tsv"));
    let assets = corpus_assets(&listed);
    let cases_dir = mistakes.join("cases");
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
    assert!(!dirs.is_empty(), "the mistake corpus has cases");
    let mut problems = Vec::new();
    // Fail if any stray `answer.txt` sits outside a valid case folder.
    for entry in fs::read_dir(&cases_dir).unwrap_or_else(|error| panic!("{}: {error}", cases_dir.display())) {
        let entry = entry.expect("a case entry");
        let name = entry.file_name().into_string().expect("a UTF-8 entry name");
        if entry.file_type().expect("an entry type").is_file() && name == "answer.txt" {
            problems.push("cases/answer.txt: answer file without a case".to_string());
        } else if entry.file_type().expect("an entry type").is_dir() && name.contains('.') && entry.path().join("answer.txt").is_file() {
            problems.push(format!("cases/{name}/answer.txt: answer file without a case"));
        }
    }
    for dir_name in &dirs {
        let case_dir = cases_dir.join(dir_name);
        let row_path = case_dir.join("case.tsv");
        if !row_path.is_file() {
            problems.push(format!("{dir_name}: missing case.tsv (orphan folder or answer file without a case)"));
            continue;
        }
        let answer_path = case_dir.join("answer.txt");
        if !answer_path.is_file() {
            problems.push(format!("{dir_name}: missing answer.txt"));
            continue;
        }
        let rows: Vec<String> = read(row_path.clone())
            .lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .map(str::to_string)
            .collect();
        assert_eq!(rows.len(), 1, "{}: expected exactly one case row", row_path.display());
        let cells: Vec<&str> = rows[0].split('\t').collect();
        let (number, slug, own) = (cells[0], cells[1], cells[2]);
        assert_eq!(format!("{number}-{slug}"), *dir_name, "{}: folder name must match `<number>-<slug>`", row_path.display());
        let mut owned = stillwater.clone();
        let mut paths = Vec::new();
        for file in own.split('+') {
            let path = format!("{file}.pr");
            let wrong = read(case_dir.join(&path));
            match owned.iter_mut().find(|(at, _)| *at == path) {
                Some((_, text)) => *text = wrong,
                None => owned.push((path.clone(), wrong)),
            }
            paths.push(path);
        }
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let said = match compile(&Folder { root: ROOT, header: HEADER, files: &files, assets: &assets, drawings: &[] }) {
            Compiled::Built(_) => "compiles\n".to_string(),
            Compiled::Refused(refused) => refused.text(&files),
        };
        let expected = format!("== {number} {slug} ({})\n\n{said}", paths.join(", "));
        let recorded = read(answer_path);
        if recorded != expected {
            let mut problem = String::new();
            let _ = write!(problem, "{number} {slug}: said\n{expected}\nrecorded\n{recorded}");
            problems.push(problem);
        }
    }
    assert!(problems.is_empty(), "{} cases not said as recorded:\n{}", problems.len(), problems.join("\n\n"));
}

/// Adding a `take` to `main.pr` or to a new file in a subfolder changes no
/// byte of what ships: plan, server program, views, scene assets and scene
/// names are byte-identical. In the editor map (which lists every `.pr`
/// file of the folder and is never sent to a device), a `take` added to
/// `main.pr` changes nothing, and a new file holding only a `take` adds
/// exactly that one `map.files` entry while every theme color, component,
/// element, look and span stays identical. A `take` that fails to compile
/// fails the whole folder.
#[test]
fn adding_a_take_changes_no_shipped_byte() {
    fn map_body_by_path(map: &primer_compile::map::Map) -> String {
        let json = map.json();
        let (_, tail) = json.split_once(",\"theme\":[").expect("map json holds theme and components");
        let needle = "{\"file\":";
        let mut out = String::with_capacity(tail.len());
        let mut rest = tail;
        while let Some((before, after)) = rest.split_once(needle) {
            out.push_str(before);
            let (index, remaining) = after.split_once(',').expect("comma after file index");
            let index: usize = index.parse().expect("numeric file index");
            let path = &map.files[index].path;
            let _ = write!(out, "{{\"file\":\"{path}\",");
            rest = remaining;
        }
        out.push_str(rest);
        out
    }

    let main = "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string)

component Hello
  on signed_up
    start

  action start(plan: string)
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
";
    let welcome = "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
";
    let test_file = "\
test \"a tap closes the welcome\"
  event signed_up plan=\"free\"
  expect route welcome
  tap \"close\"
  expect ended
";
    let base_files = [("main.pr", main), ("welcome.pr", welcome), ("main.test.pr", test_file)];
    let Compiled::Built(base) = compile(&Folder { root: ROOT, header: HEADER, files: &base_files, assets: &[], drawings: &[] }) else {
        panic!("base folder compiles");
    };

    let main_with_take = format!(
        "{main}\ntake departure\n  event signed_up plan=\"free\"\n  expect route welcome\n  tap \"close\"\n  expect ended\n"
    );
    let subfolder_take = "\
take second_story
  event signed_up plan=\"pro\"
  expect has \"title\"
  tap \"close\"
  expect ended
";
    let with_take_files = [
        ("main.pr", main_with_take.as_str()),
        ("welcome.pr", welcome),
        ("main.test.pr", test_file),
        ("recordings/launch.pr", subfolder_take),
    ];
    let Compiled::Built(with_take) = compile(&Folder { root: ROOT, header: HEADER, files: &with_take_files, assets: &[], drawings: &[] }) else {
        panic!("folder with takes compiles");
    };
    assert_eq!(with_take.plan, base.plan, "plan bytes are identical with takes");
    assert_eq!(with_take.server, base.server, "server bytes are identical with takes");
    assert_eq!(with_take.scene_assets, base.scene_assets, "scene assets are identical with takes");
    assert_eq!(with_take.names, base.names, "scene names are identical with takes");

    // A new take-only file adds exactly that one file entry and the `takes`
    // rows to the editor map, and every theme color, component, element, look,
    // flow and span stays unchanged.
    assert_eq!(with_take.map.files.len(), base.map.files.len() + 1);
    let added: Vec<&primer_compile::map::MapFile> =
        with_take.map.files.iter().filter(|file| !base.map.files.contains(file)).collect();
    assert_eq!(added, [&primer_compile::map::MapFile { path: "recordings/launch.pr".into(), shipped: false }]);
    let without_added: Vec<primer_compile::map::MapFile> =
        with_take.map.files.iter().filter(|file| file.path != "recordings/launch.pr").cloned().collect();
    assert_eq!(without_added, base.map.files);
    assert_eq!(with_take.map.takes.len(), 2, "map exposes both takes");
    let mut with_take_no_takes = with_take.map.clone();
    with_take_no_takes.takes.clear();
    assert_eq!(
        map_body_by_path(&with_take_no_takes),
        map_body_by_path(&base.map),
        "editor map gains only the take file entry and take rows and nothing else moves"
    );

    let main_only_files = [("main.pr", main_with_take.as_str()), ("welcome.pr", welcome), ("main.test.pr", test_file)];
    let Compiled::Built(main_only) = compile(&Folder { root: ROOT, header: HEADER, files: &main_only_files, assets: &[], drawings: &[] }) else {
        panic!("folder with take in main compiles");
    };
    assert_eq!(main_only.plan, base.plan);
    assert_eq!(main_only.map.takes.len(), 1, "map exposes the take in main.pr");
    let mut main_only_no_takes = main_only.map.clone();
    main_only_no_takes.takes.clear();
    assert_eq!(main_only_no_takes, base.map, "editor map outside takes is identical with a take in main.pr");
    assert_eq!(with_take.tests.iter().filter(|item| item.kind == primer_compile::TestKind::Take).count(), 2);

    // A broken take fails `compile`, and so stops a publish.
    let broken_take = "\
take broken
  event signed_up plan=\"free\"
  tap \"nonexistent\"
";
    let broken_files = [
        ("main.pr", main),
        ("welcome.pr", welcome),
        ("main.test.pr", test_file),
        ("recordings/broken.pr", broken_take),
    ];
    assert!(matches!(
        compile(&Folder { root: ROOT, header: HEADER, files: &broken_files, assets: &[], drawings: &[] }),
        Compiled::Refused(_)
    ));
}

/// Adding `preview` blocks to Stillwater's `plan-card.pr` and `paywall.pr`
/// (in memory, leaving committed fixtures untouched) changes no byte of what
/// ships: plan, server program, views, scene assets, and scene names are
/// byte-identical, while the editor map carries every preview with its
/// evaluated prop values. A broken preview fails `compile`.
#[test]
fn adding_previews_to_stillwater_changes_no_shipped_byte() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);
    assert!(base.map.previews.is_empty());

    let card_previews = "\npreview \"Checked\"\n  PlanCard(name=\"Yearly\", price=\"$59.99\", on=true)\n\npreview \"Unchecked\"\n  PlanCard(name=\"Monthly\", price=\"$9.99\", on=false)  color-scheme=\"dark\"\n";
    let paywall_previews = "\npreview \"Default\"\n  Paywall(\n    headline=\"Ten quiet minutes, every day.\",\n    plans=[\n      Choice(\n        plan=\"annual\",\n        name=\"Yearly\",\n        product=Product(\n          id=\"stillwater.pro.yearly\",\n          title=\"Yearly\",\n          price=\"$59.99\",\n          period=\"year\",\n          per_month=some(\"$4.99\"),\n          owned=false,\n          offer=some(\"free_trial\"),\n          offer_price=none,\n          offer_period=some(\"week\"),\n          offer_units=some(1),\n          offer_periods=some(1),\n          offer_eligible=some(true)\n        )\n      )\n    ],\n    selected=\"annual\",\n    busy=false,\n    failed=false\n  )\n\npreview \"Purchase failed\"\n  Paywall(\n    headline=\"Ten quiet minutes, every day.\",\n    plans=[],\n    selected=\"monthly\",\n    busy=false,\n    failed=true\n  )\n";

    let with_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| {
            let next = match path.as_str() {
                "plan-card.pr" => format!("{text}{card_previews}"),
                "paywall.pr" => format!("{text}{paywall_previews}"),
                _ => text.clone(),
            };
            (path.clone(), next)
        })
        .collect();
    let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let with_previews = built("stillwater with previews", &with_files);

    assert_eq!(with_previews.plan, base.plan, "plan bytes are identical with previews");
    assert_eq!(with_previews.server, base.server, "server bytes are identical with previews");
    assert_eq!(with_previews.scene_assets, base.scene_assets, "scene assets are identical with previews");
    assert_eq!(with_previews.names, base.names, "scene names are identical with previews");
    assert_eq!(with_previews.tests, base.tests, "compiled tests are identical with previews");

    let names: Vec<(&str, &str)> = with_previews
        .map
        .previews
        .iter()
        .map(|preview| (preview.component_name.as_str(), preview.name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Paywall", "Default"),
            ("Paywall", "Purchase failed"),
            ("PlanCard", "Checked"),
            ("PlanCard", "Unchecked"),
        ]
    );
    let checked = with_previews.map.previews.iter().find(|p| p.name == "Checked").expect("Checked");
    assert_eq!(checked.props.len(), 3);
    assert_eq!(checked.props[0].value, primer_compile::map::MapPreviewValue::String("Yearly".to_owned()));
    assert_eq!(checked.props[1].value, primer_compile::map::MapPreviewValue::String("$59.99".to_owned()));
    assert_eq!(checked.props[2].value, primer_compile::map::MapPreviewValue::Boolean(true));

    // A broken preview fails `compile`, and so stops a publish.
    let broken_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| {
            let next = if path == "plan-card.pr" {
                format!("{text}\npreview \"Broken\"\n  PlanCard(name=\"Yearly\")\n")
            } else {
                text.clone()
            };
            (path.clone(), next)
        })
        .collect();
    let broken_files: Vec<(&str, &str)> = broken_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    assert!(matches!(
        compile(&Folder { root: ROOT, header: HEADER, files: &broken_files, assets: &[], drawings: &[] }),
        Compiled::Refused(_)
    ));
}

/// Adding recordings (in `main.pr` and in `recordings/launch.pr`, in memory,
/// leaving committed fixtures untouched) changes zero shipped bytes of
/// Stillwater: plan, server program, views, scene assets, and scene names are
/// byte-identical, while `Built::recordings` holds each compiled recording.
/// Broken recordings (both broken-to-compile and broken-to-read) fail `compile`.
#[test]
fn adding_recordings_to_stillwater_changes_no_shipped_byte() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);
    assert!(base.recordings.is_empty());

    let main_use = "use recording-device, recording-export from \"nux/recording\"\n";
    let main_tail = "\

take intro_take
  given who.plan = \"free\"
  given pro = false
  given headline = \"calm\"
  given annual_product.id = \"stillwater.pro.yearly\"
  given monthly_product.id = \"stillwater.pro.monthly\"
  given offer_product.id = \"stillwater.pro.yearly.offer\"
  clock to 09:00
  event onboarding_completed
  tap \"close\"

keyframes intro_rec
  0s opacity=1
  3s opacity=1

component MainIntroRecording
  view
    column width=1920 height=1080 animation=\"intro_rec\"
      recording-device id=\"phone\" take=intro_take
      recording-export fps=60
";
    let launch_rec = "\
use recording-device, recording-camera, recording-export from \"nux/recording\"

keyframes launch_rec
  0s opacity=1
  4s opacity=1

component LaunchRecording
  view
    column width=1080 height=1920 animation=\"launch_rec\"
      recording-device id=\"phone\" take=intro_take width=390 height=844
      recording-camera id=\"cam\" target=\"title\" target-device=\"phone\"
      recording-export poster=1s
";

    let mut with_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| {
            let next = if path == "main.pr" {
                format!("{main_use}{text}{main_tail}")
            } else {
                text.clone()
            };
            (path.clone(), next)
        })
        .collect();
    with_owned.push(("recordings/launch.pr".into(), launch_rec.into()));
    let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let with_recordings = built("stillwater with recordings", &with_files);

    assert_eq!(with_recordings.plan, base.plan, "plan bytes are identical with recordings");
    assert_eq!(with_recordings.server, base.server, "server bytes are identical with recordings");
    assert_eq!(with_recordings.scene_assets, base.scene_assets, "scene assets are identical with recordings");
    assert_eq!(with_recordings.names, base.names, "scene names are identical with recordings");
    assert_eq!(with_recordings.recordings.len(), 2);
    assert!(with_recordings.recordings.iter().any(|r| r.component == "MainIntroRecording" && r.file == "main.pr"));
    assert!(with_recordings.recordings.iter().any(|r| r.component == "LaunchRecording" && r.file == "recordings/launch.pr"));
    for rec in &with_recordings.recordings {
        assert_eq!(rec.artboard.name, format!("rec_{}", rec.component));
        assert!(
            rec.artboard.plan.starts_with(&primer_plan::bytes::PLAN_MAGIC),
            "{} artboard command-view plan bytes must be emitted",
            rec.component
        );
        for tag in &rec.tags {
            assert!(tag.node.object.0 > 0, "{} tag {} must have an artboard object id", rec.component, tag.tag);
            assert!(!tag.node.name.is_empty(), "{} tag {} must have an artboard node name", rec.component, tag.tag);
        }
    }

    // Broken-to-compile and broken-to-read recordings fail `compile`, and so stop a publish.
    let broken_compile = "\
use recording-device from \"nux/recording\"

component BrokenCompile
  view
    column width=1921 height=1080
      recording-device id=\"phone\" take=missing
";
    let broken_read = "\
use recording-device from \"nux/recording\"

component BrokenRead
  action nope(@@@)
    invalid syntax === \"unclosed
  view
    column width=1920 height=1080
      recording-device id=\"phone\" take=intro_take
";
    let mut broken_owned = base_owned.clone();
    broken_owned.push(("recordings/broken_compile.pr".into(), broken_compile.into()));
    broken_owned.push(("recordings/broken_read.pr".into(), broken_read.into()));
    let broken_files: Vec<(&str, &str)> = broken_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    assert!(matches!(
        compile(&Folder { root: ROOT, header: HEADER, files: &broken_files, assets: &[], drawings: &[] }),
        Compiled::Refused(_)
    ));
}

/// A recording that uses Stillwater's own `Paywall` and `PlanCard` compiles
/// its artboard: the recording's emit runs apart from the shipped one, and
/// what those components need from the rest of the Experience (the theme and
/// styles, a `nux/store` Product, a top-level `fn`, their own state and
/// actions) is there for it. The artboard draws them (it is larger than a
/// recording of the phone alone), and nothing shipped changes (UNIV-8160).
#[test]
fn a_recording_that_uses_stillwaters_paywall_compiles_its_artboard() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);

    let take = "\n\
take intro_take
  given who.plan = \"free\"
  given pro = false
  given headline = \"calm\"
  given annual_product.id = \"stillwater.pro.yearly\"
  given monthly_product.id = \"stillwater.pro.monthly\"
  given offer_product.id = \"stillwater.pro.yearly.offer\"
  clock to 09:00
  event onboarding_completed
  tap \"close\"
";
    let recordings = "\
use recording-device from \"nux/recording\"
use Product from \"nux/store\"
use Paywall, Choice from \"paywall\"
use PlanCard from \"plan-card\"

fn headline_line(): string = \"Ten quiet minutes, every day.\"

keyframes paywall_rec
  0s opacity=1
  3s opacity=1

keyframes phone_rec
  0s opacity=1
  3s opacity=1

component PaywallRecording
  state plan: enum<\"annual\", \"monthly\", \"annual_offer\"> = \"annual\"
  action choose(picked: enum<\"annual\", \"monthly\", \"annual_offer\">)
    plan = picked
  action reset
    plan = \"annual\"
  view
    column width=1080 height=1920 animation=\"paywall_rec\"
      recording-device id=\"phone\" take=intro_take
      Paywall(headline=headline_line(), plans=[Choice(plan=\"annual\", name=\"Yearly\", product=Product(id=\"stillwater.pro.yearly\", title=\"Yearly\", price=\"$59.99\", period=\"year\", per_month=some(\"$4.99\"), owned=false, offer=some(\"free_trial\"), offer_price=none, offer_period=some(\"week\"), offer_units=some(1), offer_periods=some(1), offer_eligible=some(true)))], selected=plan, busy=false, failed=false, select=choose, buy=reset, restore=reset, close=reset)
      PlanCard(name=\"Yearly\", price=\"$59.99\", on=true, press=reset)

component PhoneRecording
  view
    column width=1080 height=1920 animation=\"phone_rec\"
      recording-device id=\"phone\" take=intro_take
";
    let mut with_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| (path.clone(), if path == "main.pr" { format!("{text}{take}") } else { text.clone() }))
        .collect();
    with_owned.push(("recordings/paywall.pr".into(), recordings.into()));
    let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let with_recordings = built("stillwater with a recording of the paywall", &with_files);

    assert_eq!(with_recordings.plan, base.plan, "plan bytes");
    assert_eq!(with_recordings.server, base.server, "server bytes");
    assert_eq!(with_recordings.scene_assets, base.scene_assets, "scene assets");
    assert_eq!(with_recordings.names, base.names, "scene names");

    let of = |component: &str| with_recordings.recordings.iter().find(|r| r.component == component).unwrap_or_else(|| panic!("no recording {component}"));
    let (paywall, phone) = (of("PaywallRecording"), of("PhoneRecording"));
    assert_eq!(paywall.artboard.name, "rec_PaywallRecording");
    assert!(
        paywall.artboard.plan.len() > phone.artboard.plan.len(),
        "the paywall's artboard draws the Paywall and PlanCard: {} bytes against {} for the phone alone",
        paywall.artboard.plan.len(),
        phone.artboard.plan.len()
    );
    assert!(paywall.tags.iter().all(|tag| tag.node.object.0 > 0), "every tag has its node");
}

/// Recordings with `on`, with `task`, with both, and with `props`, `state`,
/// `action`, and `animator` all compile through `primer_folder::compile` and
/// leave every shipped byte of Stillwater (plan, server, views, scene assets,
/// and scene names) byte-identical.
#[test]
fn adding_recordings_with_on_and_task_to_stillwater_changes_no_shipped_byte() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);

    let main_use = "use recording-device from \"nux/recording\"\n";
    let main_tail = "\

take member_take
  given who.plan = \"free\"
  given pro = false
  given headline = \"calm\"
  given annual_product.id = \"stillwater.pro.yearly\"
  given monthly_product.id = \"stillwater.pro.monthly\"
  given offer_product.id = \"stillwater.pro.yearly.offer\"
  clock to 09:00
  event onboarding_completed
  tap \"close\"

keyframes member_rec
  0s opacity=1
  3s opacity=1

keyframes member_pulse
  \"caption\"
    0s opacity=1
    1s opacity=0.9

component MainOnRecording
  state seen = false
  on onboarding_completed
    mark
  action mark
    seen = true
  view
    column width=1920 height=1080 animation=\"member_rec\"
      recording-device id=\"phone\" take=member_take
";
    let extra_recs = "\
use recording-device from \"nux/recording\"
use onboarding_completed from \"main\"

keyframes extra_rec
  0s opacity=1
  3s opacity=1

component TaskOnlyRecording
  state ready = false
  state count = 0
  task tick  when ready  key=count
    after(1s, bump)
  action bump
    count = count + 1
  view
    column width=1920 height=1080 animation=\"extra_rec\"
      recording-device id=\"phone\" take=member_take

component BothOnAndTaskRecording
  state armed = false
  on onboarding_completed
    arm
  task settle  when armed
    change(disarm)
  action arm
    armed = true
  action disarm
    armed = false
  view
    column width=1920 height=1080 animation=\"extra_rec\"
      recording-device id=\"phone\" take=member_take

component FullMemberRecording
  props
    label: string
  state armed = false
  state count = 0
  on onboarding_completed
    arm
  task tick  when armed  key=count
    after(1s, bump)
  action arm
    armed = true
  action bump
    count = count + 1
  animator
    layer mood
      entry
        to idle
      state idle  animation=\"member_pulse\"
  view
    column width=1920 height=1080 animation=\"extra_rec\"
      text label id=\"caption\"
      recording-device id=\"phone\" take=member_take
";
    let mut with_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| {
            let next = if path == "main.pr" {
                format!("{main_use}{text}{main_tail}")
            } else {
                text.clone()
            };
            (path.clone(), next)
        })
        .collect();
    with_owned.push(("recordings/members.pr".into(), extra_recs.into()));
    let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let with_recordings = built("stillwater with on/task recordings", &with_files);

    assert_eq!(with_recordings.plan, base.plan, "plan bytes are identical with on/task recordings");
    assert_eq!(with_recordings.server, base.server, "server bytes are identical with on/task recordings");
    assert_eq!(with_recordings.scene_assets, base.scene_assets, "scene assets are identical with on/task recordings");
    assert_eq!(with_recordings.names, base.names, "scene names are identical with on/task recordings");
    assert_eq!(with_recordings.recordings.len(), 4);
    assert!(with_recordings.recordings.iter().any(|r| r.component == "MainOnRecording"));
    assert!(with_recordings.recordings.iter().any(|r| r.component == "TaskOnlyRecording"));
    assert!(with_recordings.recordings.iter().any(|r| r.component == "BothOnAndTaskRecording"));
    assert!(with_recordings.recordings.iter().any(|r| r.component == "FullMemberRecording"));
    for rec in &with_recordings.recordings {
        assert_eq!(rec.artboard.name, format!("rec_{}", rec.component));
        assert!(
            rec.artboard.plan.starts_with(&primer_plan::bytes::PLAN_MAGIC),
            "{} artboard command-view plan bytes must be emitted",
            rec.component
        );
        for tag in &rec.tags {
            assert!(tag.node.object.0 > 0, "{} tag {} must have an artboard object id", rec.component, tag.tag);
        }
    }
}

/// A mis-indented body under a top-level `take` or `preview` (odd spaces, tab,
/// or a dashed comment) fails `compile`, which `nux check`, `nux build` and a
/// publish all run, with `syntax.bad_indent`.
#[test]
fn misindented_take_and_preview_bodies_are_refused() {
    let base_owned = folder("stillwater");

    let cases: [(&str, &str, &str); 4] = [
        (
            "preview with 3-space indent",
            "plan-card.pr",
            "\npreview \"BadIndent\"\n   PlanCard(name=\"Yearly\", price=\"$59.99\", on=true)\n",
        ),
        (
            "preview with tab indent",
            "plan-card.pr",
            "\npreview \"TabIndent\"\n\tPlanCard(name=\"Yearly\", price=\"$59.99\", on=true)\n",
        ),
        (
            "take with 3-space indent",
            "main.pr",
            "\ntake bad_indent\n   size 390x844\n",
        ),
        (
            "take with tab indent",
            "main.pr",
            "\ntake tab_indent\n\tsize 390x844\n",
        ),
    ];

    for (label, target, suffix) in cases {
        let modified: Vec<(String, String)> = base_owned
            .iter()
            .map(|(path, text)| {
                let next = if path == target { format!("{text}{suffix}") } else { text.clone() };
                (path.clone(), next)
            })
            .collect();
        let files: Vec<(&str, &str)> = modified.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();

        let Compiled::Refused(refused) = compile(&Folder { root: ROOT, header: HEADER, files: &files, assets: &[], drawings: &[] }) else {
            panic!("{label}: ordinary compile must refuse mis-indented authoring block");
        };
        assert!(
            refused.refusals.iter().any(|r| r.id == "syntax.bad_indent"),
            "{label}: expected syntax.bad_indent in ordinary compile, got: {:#?}",
            refused.refusals
        );
    }
}

/// A comment at the left margin inside a top-level `preview` or `take`, with
/// blank lines around it, belongs to the block: the folder compiles and
/// ships the exact bytes of the clean folder.
#[test]
fn a_margin_comment_inside_a_take_or_preview_belongs_to_it() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);

    let cases: [(&str, &str, &str); 3] = [
        (
            "preview with a margin comment before its body",
            "plan-card.pr",
            "\npreview \"Demo\"\n// the yearly card\n  PlanCard(name=\"Yearly\", price=\"$59.99\", on=true)\n",
        ),
        (
            "preview with blank lines and a margin comment before its body",
            "plan-card.pr",
            "\npreview \"Demo\"\n\n// the yearly card\n\n  PlanCard(name=\"Yearly\", price=\"$59.99\", on=true)\n",
        ),
        (
            "take with a margin comment between its steps",
            "main.pr",
            "\ntake departure\n  event onboarding_completed\n// then close it\n  tap \"close\"\n",
        ),
    ];

    for (label, target, suffix) in cases {
        let modified: Vec<(String, String)> = base_owned
            .iter()
            .map(|(path, text)| {
                let next = if path == target { format!("{text}{suffix}") } else { text.clone() };
                (path.clone(), next)
            })
            .collect();
        let files: Vec<(&str, &str)> = modified.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();

        let published = built(label, &files);
        assert_eq!(published.plan, base.plan, "{label}: publish plan bytes match base");
        assert_eq!(published.server, base.server, "{label}: publish server bytes match base");
        assert_eq!(published.scene_assets, base.scene_assets, "{label}: publish scene assets match base");
        assert_eq!(published.names, base.names, "{label}: publish scene names match base");
    }
}

/// A recording whose timeline calls a top-level `fn rec_alpha(): number = 0.5`
/// that nothing shipped calls (UNIV-8163 finding 2; a frame's value is written
/// out or worked out from a `fn`, never a `derive`): `compile`, which a
/// publish runs, lets neither `rec_alpha` nor the recording-only `keyframes`
/// block change a single shipped byte of the plan, server program, views,
/// scene assets, or scene names.
#[test]
fn recording_only_block_and_fn_ship_nothing() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);

    let main_use = "use recording-device from \"nux/recording\"\n";
    let main_tail = "\n\
fn rec_alpha(): number = 0.5

take rec_take
  given who.plan = \"free\"
  given pro = false
  given headline = \"calm\"
  given annual_product.id = \"stillwater.pro.yearly\"
  given monthly_product.id = \"stillwater.pro.monthly\"
  given offer_product.id = \"stillwater.pro.yearly.offer\"
  clock to 09:00
  event onboarding_completed
  tap \"close\"

keyframes rec_timeline
  0s opacity=rec_alpha()
  3s opacity=1

component RecordingOnly
  view
    column width=1920 height=1080 animation=\"rec_timeline\"
      recording-device id=\"phone\" take=rec_take
";

    let with_owned: Vec<(String, String)> = base_owned
        .iter()
        .map(|(path, text)| {
            let next = if path == "main.pr" {
                format!("{main_use}{text}{main_tail}")
            } else {
                text.clone()
            };
            (path.clone(), next)
        })
        .collect();
    let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();

    let compiled = built("stillwater with recording-only derive", &with_files);
    assert_eq!(compiled.plan, base.plan, "compiled plan bytes match base with recording-only derive");
    assert_eq!(compiled.server, base.server, "compiled server bytes match base with recording-only derive");
    assert_eq!(compiled.scene_assets, base.scene_assets, "compiled scene assets match base with recording-only derive");
    assert_eq!(compiled.names, base.names, "compiled scene names match base with recording-only derive");
    assert_eq!(compiled.recordings.len(), 1);
}

/// What the folder adds to Stillwater, each one broken, as `(label, file,
/// text appended to it)`: a take, a recording, a preview and a `keyframes`
/// block nothing plays.
const BROKEN_UNSHIPPED: [(&str, &str, &str); 4] = [
    ("a take that does not compile", "main.pr", "\ntake broken_take\n  tapp \"close\"\n"),
    (
        "a recording that does not compile",
        "recordings/broken.pr",
        "use recording-device from \"nux/recording\"\n\ntake rec_take\n  event onboarding_completed\n\nkeyframes broken_rec\n  0s opacity=1\n  3s opacity=1\n\ncomponent BrokenRecording\n  view\n    column width=361 height=640 animation=\"broken_rec\"\n      recording-device id=\"phone\" take=rec_take\n",
    ),
    ("a preview that does not compile", "plan-card.pr", "\npreview \"Broken\"\n  PlanCard(nam=\"Yearly\")\n"),
    ("a keyframes block nothing plays that does not compile", "main.pr", "\nkeyframes unplayed\n  0s bogus=1\n  1s opacity=1\n"),
];

/// A publish, `nux build` and `nux check` all run `compile`, which compiles
/// and checks the whole folder (Levi, 2026-12-08 07:41: "a broke program is
/// a broken program"): a broken take, recording, preview or unplayed
/// `keyframes` block stops it.
#[test]
fn a_publish_is_refused_while_anything_in_the_folder_is_broken() {
    let base_owned = folder("stillwater");
    for (label, target, text) in BROKEN_UNSHIPPED {
        let mut files_owned = base_owned.clone();
        match files_owned.iter_mut().find(|(path, _)| path == target) {
            Some((_, existing)) => existing.push_str(text),
            None => files_owned.push((target.to_string(), text.to_string())),
        }
        let files: Vec<(&str, &str)> = files_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let folder = Folder { root: ROOT, header: HEADER, files: &files, assets: &[], drawings: &[] };
        assert!(matches!(compile(&folder), Compiled::Refused(_)), "{label}: the folder is refused");
    }
}

/// A `keyframes` block nothing plays is checked, and ships nothing: the
/// plan, server program, views, scene assets and names are byte for byte
/// Stillwater's, a value worked out in parentheses included (UNIV-8213
/// round 4: working it out must not write a row into the shipped plan).
#[test]
fn a_keyframes_block_nothing_plays_ships_nothing() {
    let base_owned = folder("stillwater");
    let base_files: Vec<(&str, &str)> = base_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let base = built("stillwater base", &base_files);
    for (label, block) in [
        ("a written value", "\nkeyframes unplayed\n  0s opacity=0.5\n  1s opacity=1\n"),
        ("a worked value", "\nkeyframes unplayed\n  0s opacity=(0.5 + 0)\n  1s opacity=1\n"),
    ] {
        let mut with_owned = base_owned.clone();
        if let Some((_, main)) = with_owned.iter_mut().find(|(path, _)| path == "main.pr") {
            main.push_str(block);
        }
        let with_files: Vec<(&str, &str)> = with_owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let with_block = built(label, &with_files);
        assert_eq!(with_block.plan, base.plan, "{label}: plan bytes");
        assert_eq!(with_block.server, base.server, "{label}: server bytes");
        assert_eq!(with_block.scene_assets, base.scene_assets, "{label}: scene assets");
        assert_eq!(with_block.names, base.names, "{label}: scene names");
    }
}
