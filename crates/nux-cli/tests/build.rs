//! `nux build`, run through [`nux_cli::run`] on folders written to a
//! temporary folder. The oracles are the compiler, for the plan and the
//! views (the bytes [`primer_folder::compile`] gives for the same files under
//! the same name), the files of the folder, for each file the views draw,
//! and the manifest's schema, read by a strict JSON reader: every file it
//! names is in `<out>` under that name, with that size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use nux_cli::{CLEAN, REFUSED, STUCK, WRONG, run, symbol_drawings};
use primer_compile::{Asset, AssetKind, Header};
use primer_folder::{Built, Compiled, Folder as Source, ROOT};

mod json;

/// Stillwater's six files, its test file last.
const STILLWATER: [(&str, &str); 6] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../../primer-compile/fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../../primer-compile/fixtures/stillwater/done.pr")),
    ("main.test.pr", include_str!("../../primer-compile/fixtures/stillwater/main.test.pr")),
];

/// A root that shows a picture and a text in a font of the folder.
const DRAWN: &str = "font \"Brand\"
  400 = \"assets/brand.ttf\"

routes nav
  page \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"page\"))
  view
    for e in stack(nav) key=e.id
      Page

component Page
  view
    column
      image \"assets/hero.png\" id=\"hero\" width=320
      text \"Welcome\" id=\"welcome\" font-family=\"Brand\"
";

/// A folder of its own under the test's temporary folder, removed when it
/// is dropped.
struct Folder {
    path: PathBuf,
}

impl Folder {
    fn with(files: &[(&str, &[u8])]) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("TEST_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = base.join(format!("nux-build-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&path);
        for (name, bytes) in files {
            let at = path.join(name);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, bytes).unwrap();
        }
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn texts(files: &[(&str, &str)]) -> Self {
        let bytes: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (*name, text.as_bytes())).collect();
        Self::with(&bytes)
    }

    fn name(&self) -> String {
        self.path.file_name().unwrap().to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// What `nux build <folder> <out>` writes and its exit code, with `more`
/// after them.
fn build(folder: &Folder, out: &Path, more: &[&str]) -> (String, i32) {
    let mut args = vec![OsString::from("build"), folder.path.clone().into_os_string(), out.as_os_str().to_os_string()];
    args.extend(more.iter().map(OsString::from));
    let mut written = Vec::new();
    let code = run(&args, &mut written);
    (String::from_utf8(written).unwrap(), code)
}

/// What the compiler builds of `files` beside `assets`, handed in as `nux
/// build` reads a folder, in the order of their paths, and named as a
/// publish names the Experience `name`. The plan's bytes follow the order
/// the files are handed in.
fn compiled(files: &[(&str, &str)], assets: &[Asset<'_>], name: &str) -> Built {
    let mut files = files.to_vec();
    files.sort_unstable();
    let drawings = symbol_drawings();
    let header = primer_folder::header(name);
    match primer_folder::compile(&Source { root: ROOT, header, files: &files, assets, drawings: &drawings }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    }
}

/// The first bytes of a PNG of `width` by `height` pixels: its signature
/// and header chunk.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes
}

/// Each file the manifest names, as `(key, sha256, size)`: the plan, the
/// views, then each drawn file; and that each is in `out` under its key
/// with its size, and a drawn file under `sha256/` by its hash.
fn named(manifest: &json::Value, out: &Path) -> Vec<(String, String, u64)> {
    let entry = |value: &json::Value| (value["key"].as_str().unwrap().to_owned(), value["sha256"].as_str().unwrap().to_owned(), value["sizeBytes"].as_u64().unwrap());
    let mut files = vec![entry(&manifest["plan"])];
    files.extend(manifest["assets"].as_array().unwrap().iter().map(entry));
    for (key, sha256, size) in &files {
        let on_disk = fs::metadata(out.join(key)).unwrap_or_else(|error| panic!("`{key}` is not in the folder written: {error}"));
        assert_eq!(on_disk.len(), *size, "{key}");
        assert_eq!(sha256.len(), 64, "{key}");
        assert!(sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{key}: {sha256}");
    }
    files
}

/// Stillwater builds: the plan and the views are the compiler's bytes for
/// the same files, the manifest names them by where they are, and it draws
/// no file of the folder, so none is under `sha256/`. It runs no test, so
/// a folder whose test fails builds the same.
#[test]
fn stillwater_is_written_as_the_compiler_builds_it() {
    let folder = Folder::texts(&STILLWATER);
    let out = folder.path.join("out");
    let (text, code) = build(&folder, &out, &[]);
    assert_eq!(code, CLEAN, "{text}");
    assert_eq!(text, format!("Wrote plan.bin to `{}`, each named in manifest.json.\n", out.display()));
    let built = compiled(&STILLWATER, &[], &folder.name());
    assert_eq!(fs::read(out.join("plan.bin")).unwrap(), built.plan);
    assert_eq!(built.server, None);
    assert!(!out.join("server.bin").exists() && !out.join("sha256").exists());
    let manifest = json::parse(&fs::read_to_string(out.join("manifest.json")).unwrap()).expect("the manifest is one JSON value");
    assert_eq!(manifest["schema"].as_str(), Some("nuxie.nux-publication.v1"));
    let keys: Vec<String> = named(&manifest, &out).into_iter().map(|(key, _, _)| key).collect();
    assert_eq!(keys, ["plan.bin"]);
    // A test that fails, as `nux check` says, fails no build.
    let (_, test_text) = STILLWATER[5];
    let failing_test = test_text.replacen("== \"Claim the offer\"", "== \"Not the offer\"", 1);
    assert_ne!(failing_test, test_text);
    let failing = STILLWATER.map(|(path, text)| (path, if path == "main.test.pr" { failing_test.as_str() } else { text }));
    let failing_folder = Folder::texts(&failing);
    let mut checked = Vec::new();
    assert_eq!(run(&[OsString::from("check"), failing_folder.path.clone().into_os_string()], &mut checked), REFUSED);
    let failing_out = failing_folder.path.join("out");
    assert_eq!(build(&failing_folder, &failing_out, &[]).1, CLEAN);
    assert_eq!(fs::read(failing_out.join("plan.bin")).unwrap(), compiled(&failing, &[], &failing_folder.name()).plan);
}

/// A picture and a font of the folder the views draw are each written
/// under `sha256/`, their bytes as they are in the folder; the manifest
/// names each by its path in the folder. With `--json` the command prints
/// the manifest it wrote.
#[test]
fn each_drawn_file_is_written_by_its_hash() {
    let picture = [png(640, 320), vec![7; 40]].concat();
    let font = b"not a real font, which the compiler does not read".to_vec();
    let folder = Folder::with(&[("main.pr", DRAWN.as_bytes()), ("assets/hero.png", picture.as_slice()), ("assets/brand.ttf", font.as_slice()), ("notes.txt", b"drawn by nothing".as_slice())]);
    let out = folder.path.join("build");
    let (text, code) = build(&folder, &out, &["--json"]);
    assert_eq!(code, CLEAN, "{text}");
    let said = json::parse(&text).expect("one JSON value");
    assert_eq!(said["written"].as_str(), Some(out.to_string_lossy().as_ref()));
    let manifest = json::parse(&fs::read_to_string(out.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(said["manifest"], manifest);
    let files = named(&manifest, &out);
    let assets = manifest["assets"].as_array().unwrap();
    let mut paths: Vec<(&str, &str, &str)> =
        assets.iter().map(|asset| (asset["path"].as_str().unwrap(), asset["kind"].as_str().unwrap(), asset["contentType"].as_str().unwrap())).collect();
    paths.sort_unstable();
    assert_eq!(paths, [("assets/brand.ttf", "font", "font/ttf"), ("assets/hero.png", "picture", "image/png")]);
    for (asset, (key, sha256, _)) in assets.iter().zip(&files[1..]) {
        assert_eq!(key, &format!("sha256/{sha256}"));
        let path = asset["path"].as_str().unwrap();
        assert_eq!(fs::read(out.join(key)).unwrap(), fs::read(folder.path.join(path)).unwrap(), "{path}");
    }
    let listed = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: font.len() as u64 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 640, height: 320 }, bytes: picture.len() as u64 },
        Asset { path: "notes.txt", kind: AssetKind::Other, bytes: 16 },
    ];
    let built = compiled(&[("main.pr", DRAWN)], &listed, &folder.name());
    assert_eq!(fs::read(out.join("plan.bin")).unwrap(), built.plan);
}

/// A program with a server program, `book_call`'s steps.
const BOOKING: &str = "event client started()\n\nsend post_message(text: string)  needs server\n\nsend book_call(email: string)  needs server\n  post_message(text=email)\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"ana@example.com\")\n";

/// The same program with no steps under `book_call`, so no server program.
const TOLD: &str = "event client started()\n\nsend book_call(email: string)  needs server\n\ncomponent App\n  on started\n    book\n  action book\n    book_call(email=\"ana@example.com\")\n";

/// The names in a folder `nux build` wrote, in order.
fn names_in(out: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(out).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort_unstable();
    names
}

/// A program with a server program writes what a phone runs it from and
/// no more: the server program is a publish's, and a phone never reads
/// it. Built again into the same folder with no server program, the folder
/// holds the same names, each now this build's, and a file the command
/// did not write is left.
#[test]
fn only_what_a_phone_runs_from_is_written() {
    let folder = Folder::texts(&[("main.pr", BOOKING)]);
    // Outside the folder, so the second build reads only `main.pr`.
    let target = Folder::with(&[]);
    let out = target.path.join("out");
    let (text, code) = build(&folder, &out, &[]);
    assert_eq!(code, CLEAN, "{text}");
    let built = compiled(&[("main.pr", BOOKING)], &[], &folder.name());
    assert!(built.server.is_some(), "`book_call` has steps");
    assert_eq!(names_in(&out), ["manifest.json", "plan.bin"]);
    fs::write(folder.path.join("main.pr"), TOLD).unwrap();
    fs::write(out.join("notes.txt"), "kept").unwrap();
    let (text, code) = build(&folder, &out, &[]);
    assert_eq!(code, CLEAN, "{text}");
    let told = compiled(&[("main.pr", TOLD)], &[], &folder.name());
    assert_eq!(told.server, None);
    assert_ne!(told.plan, built.plan);
    assert_eq!(names_in(&out), ["manifest.json", "notes.txt", "plan.bin"]);
    assert_eq!(fs::read(out.join("plan.bin")).unwrap(), told.plan);
    assert_eq!(fs::read_to_string(out.join("notes.txt")).unwrap(), "kept");
}

/// `--experience <id>` names the plan by that id, with no App and version
/// 0, as a publish names it; without it, the folder's own name does. Both
/// write the views of the same records. Oracle: the compiler's bytes under
/// the header written out here by hand.
#[test]
fn the_plan_is_named_by_the_experience_given() {
    let folder = Folder::texts(&STILLWATER);
    let mut files = STILLWATER.to_vec();
    files.sort_unstable();
    let drawings = symbol_drawings();
    let under = |experience: &str| match primer_folder::compile(&Source { root: ROOT, header: Header { app: "", experience, version: 0 }, files: &files, assets: &[], drawings: &drawings }) {
        Compiled::Built(built) => built,
        Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let named = folder.path.join("named");
    let (text, code) = build(&folder, &named, &["--experience", "exp_x"]);
    assert_eq!(code, CLEAN, "{text}");
    let exp_x = under("exp_x");
    assert_eq!(fs::read(named.join("plan.bin")).unwrap(), exp_x.plan);
    let labelled = folder.path.join("labelled");
    assert_eq!(build(&folder, &labelled, &[]).1, CLEAN);
    let own = under(&folder.name());
    assert_eq!(fs::read(labelled.join("plan.bin")).unwrap(), own.plan);
    assert_ne!(own.plan, exp_x.plan);
    let (text, code) = build(&folder, &folder.path.join("twice"), &["--experience", "a", "--experience", "b"]);
    assert_eq!(code, WRONG, "{text}");
    assert!(text.contains("command.flag_twice"), "{text}");
    let (text, code) = build(&folder, &folder.path.join("none"), &["--experience"]);
    assert_eq!(code, WRONG, "{text}");
    assert!(text.contains("command.no_value"), "{text}");
}

/// A refused program prints as `nux check` prints it, and nothing is
/// written: not even the folder to write into.
#[test]
fn a_refused_program_writes_nothing() {
    let folder = Folder::texts(&[("main.pr", "component {\n")]);
    let out = folder.path.join("out");
    let (text, code) = build(&folder, &out, &[]);
    assert_eq!(code, REFUSED);
    let mut checked = Vec::new();
    run(&[OsString::from("check"), folder.path.clone().into_os_string()], &mut checked);
    assert_eq!(text, String::from_utf8(checked).unwrap());
    assert!(text.ends_with(STUCK));
    assert!(!out.exists());
}

/// Piece 6b (UNIV-7398): default `nux build` never writes recordings, while
/// `nux build --recordings` writes `recordings/<Component>.nuxrec` and
/// `recordings/manifest.json` beside the build without changing a single byte
/// of `plan.bin`, `views.bin`, or shipped `manifest.json`.
#[test]
fn recordings_flag_writes_nuxrec_beside_shipped_build() {
    let main_src = r##"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column width="100%" height="100%" background-color="#e06020"
      text "Hello" id="greeting" color="#ffffff"
"##;
    let rec_src = r##"use recording-device, recording-export from "nux/recording"

take demo
  event opened
  expect text "greeting" == "Hello"

keyframes launch
  "phone"
    0s  time=0s  animation-timing-function="linear"
    1s  time=1s

component Launch
  view
    column width=360 height=640 animation="launch"
      recording-device id="phone" take=demo look="none" width="100%" height="100%"
      recording-export fps=30 made-with-nuxie=false
"##;
    let folder = Folder::texts(&[("main.pr", main_src), ("recordings/launch.pr", rec_src)]);

    let shipped = folder.path.join("shipped");
    let (text, code) = build(&folder, &shipped, &[]);
    assert_eq!(code, CLEAN, "{text}");
    assert!(!shipped.join("recordings").exists(), "default nux build must never write recordings");

    let with_rec = folder.path.join("with_rec");
    let (text, code) = build(&folder, &with_rec, &["--recordings"]);
    assert_eq!(code, CLEAN, "{text}");

    // Shipped outputs are byte-for-byte identical.
    assert_eq!(fs::read(shipped.join("plan.bin")).unwrap(), fs::read(with_rec.join("plan.bin")).unwrap());
    assert_eq!(fs::read(shipped.join("manifest.json")).unwrap(), fs::read(with_rec.join("manifest.json")).unwrap());

    // Recording binary and manifest exist beside the shipped build.
    let nuxrec = fs::read(with_rec.join("recordings").join("Launch.nuxrec")).expect("Launch.nuxrec");
    assert_eq!(&nuxrec[..4], b"PRMR", "nuxrec magic header");
    let rec_manifest = fs::read_to_string(with_rec.join("recordings").join("manifest.json")).expect("recordings/manifest.json");
    assert!(rec_manifest.contains("\"component\":\"Launch\""), "{rec_manifest}");
    assert!(rec_manifest.contains("\"artifact\":\"recordings/Launch.nuxrec\""), "{rec_manifest}");

    // Passing --recordings twice is refused.
    let (text, code) = build(&folder, &folder.path.join("twice"), &["--recordings", "--recordings"]);
    assert_eq!(code, WRONG, "{text}");
    assert!(text.contains("command.flag_twice"), "{text}");
}

#[test]
fn check_and_build_ignore_opaque_metadata_tables_in_nux_toml() {
    let main_src = r##"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  view
    column width="100%" height="100%"
      text "Hello" id="greeting"
"##;
    let test_src = r##"test "opens home"
  event opened
  expect text "greeting" == "Hello"
"##;
    let base_toml = r##"[app]
name = "ai-queue"
version = "1.0.0"
host = "nuxie/workspace@1"
"##;
    let meta_toml = r##"[app]
name = "ai-queue"
version = "1.0.0"
host = "nuxie/workspace@1"

[metadata.nuxie.functions.list_queue]
entry = "api/list_queue.ts"
mode = "read"
exposure = ["workspace"]
auth = "staff"
needs = ["records.read", "secrets.FAL_API_KEY"]
allowed_hosts = ["api.fal.ai"]
timeout_ms = 10000

[metadata.nuxie.triggers.fal_callback]
kind = "webhook"
slug = "fal-callback"
function = "list_queue"
mode = "sync"

[metadata.other]
enabled = true
"##;

    let without_meta = Folder::texts(&[
        ("nux.toml", base_toml),
        ("main.pr", main_src),
        ("main.test.pr", test_src),
    ]);
    let with_meta = Folder::texts(&[
        ("nux.toml", meta_toml),
        ("main.pr", main_src),
        ("main.test.pr", test_src),
    ]);

    let run_check = |dir: &Path| -> (String, i32) {
        let args = vec![OsString::from("check"), dir.as_os_str().to_os_string()];
        let mut written = Vec::new();
        let code = run(&args, &mut written);
        (String::from_utf8(written).unwrap(), code)
    };

    let (check_out, check_code) = run_check(&with_meta.path);
    assert_eq!(check_code, CLEAN, "nux check must pass with [metadata.*]:\n{check_out}");

    let out_base = without_meta.path.join("out");
    let out_meta = with_meta.path.join("out");
    let (b1, c1) = build(&without_meta, &out_base, &["--experience", "ai-queue"]);
    assert_eq!(c1, CLEAN, "{b1}");
    let (b2, c2) = build(&with_meta, &out_meta, &["--experience", "ai-queue"]);
    assert_eq!(c2, CLEAN, "{b2}");

    assert_eq!(
        fs::read(out_base.join("plan.bin")).unwrap(),
        fs::read(out_meta.join("plan.bin")).unwrap(),
        "[metadata.*] must not alter compiled plan bytes"
    );
    assert_eq!(
        fs::read(out_base.join("manifest.json")).unwrap(),
        fs::read(out_meta.join("manifest.json")).unwrap(),
        "[metadata.*] must not alter compiled manifest"
    );

    // Unknown top-level section and malformed metadata are still refused by `nux check`.
    let bad_typo = Folder::texts(&[
        ("nux.toml", "[app]\nname = \"ai-queue\"\n[metadata_typo]\na = 1\n"),
        ("main.pr", main_src),
    ]);
    let (typo_out, typo_code) = run_check(&bad_typo.path);
    assert_eq!(typo_code, WRONG, "unknown top-level section must be refused:\n{typo_out}");

    let bad_dup = Folder::texts(&[
        ("nux.toml", "[app]\nname = \"ai-queue\"\n[metadata.nuxie.functions.q]\na = 1\na = 2\n"),
        ("main.pr", main_src),
    ]);
    let (dup_out, dup_code) = run_check(&bad_dup.path);
    assert_eq!(dup_code, WRONG, "duplicate metadata key must be refused:\n{dup_out}");
}
