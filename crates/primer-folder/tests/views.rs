//! The views' bytes a folder builds ([`primer_folder::views`]) open with the
//! plan to what the compiler holds in memory as it writes them.
//!
//! Every fixture folder of the compiler (`primer-compile/fixtures`) with a
//! root that the compiler checks clean, Stillwater and the connector among
//! them, is built through [`primer_folder::compile`], and its views opened
//! with [`primer_views::open`]. Oracle: `check_in` and
//! `emit_with_scene` run on the same folder, which give the engine's
//! records, the address table and the files the records draw, and the
//! root's `on` lines as the checker holds them, each by the name the host
//! sends it by with the names of its values.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::fs;
use std::path::PathBuf;

use primer_compile::{Header, check_in, emit_with_scene};
use primer_folder::{Compiled, Folder, ROOT, SOURCE, compile};
use primer_plan::{Hearing, decode_plan};

const HEADER: Header<'static> = Header { app: "app", experience: "views", version: 1 };

/// The compiler's fixtures, beside this crate.
fn fixtures() -> PathBuf {
    let crate_dir = PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    crate_dir.parent().expect("the folder of the crates").join("primer-compile/fixtures")
}

/// Every `.pr` file of the fixture folder at `at`, by its path in the
/// folder, in the order of the paths.
fn folder(at: &PathBuf) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = fs::read_dir(at)
        .unwrap_or_else(|error| panic!("{}: {error}", at.display()))
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|path| path.ends_with(SOURCE))
        .map(|path| {
            let text = fs::read_to_string(at.join(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
            (path, text)
        })
        .collect();
    files.sort();
    files
}

#[test]
fn the_views_a_folder_builds_open_to_what_the_compiler_holds() {
    let mut names: Vec<String> = fs::read_dir(fixtures())
        .expect("the fixtures")
        .map(|entry| entry.expect("an entry").file_name().into_string().expect("a UTF-8 name"))
        .filter(|name| fixtures().join(name).join(format!("{ROOT}{SOURCE}")).is_file())
        .collect();
    names.sort();
    let mut built_names = Vec::new();
    let mut with_views = 0;
    for name in &names {
        let owned = folder(&fixtures().join(name));
        let files: Vec<(&str, &str)> = owned.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        // A folder the compiler refuses (`foreign` is not written in Nux)
        // builds no views: the compiler's own check refuses it too.
        let built = match compile(&Folder { root: ROOT, header: HEADER, files: &files, assets: &[], drawings: &[] }) {
            Compiled::Built(built) => built,
            Compiled::Refused(refused) => {
                assert!(check_in(&files, &[], &[], ROOT).is_err(), "{name}: refused by the folder, not by the compiler: {}", refused.text(&files));
                continue;
            }
        };
        built_names.push(name.as_str());

        let program = check_in(&files, &[], &[], ROOT).unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&files)));
        let (plan, _, scene) = emit_with_scene(&program, &HEADER).unwrap_or_else(|refused| panic!("{name}: {}", refused.text(&files)));
        let root = &program.components[program.root.0];
        let hearings: Vec<Hearing> = root
            .hearings
            .iter()
            .map(|hearing| Hearing { event: hearing.host.clone(), values: hearing.values.iter().map(|value| value.name.text.clone()).collect() })
            .collect();

        let decoded = decode_plan(&built.plan).unwrap_or_else(|error| panic!("{name}'s plan: {error}"));
        assert!(scene.file.is_empty(), "{name}: wholly command-made build emits zero .riv scene bytes");
        assert_eq!(decoded.assets, scene.assets, "{name}: the files the records draw");
        assert_eq!(decoded.hearings, hearings, "{name}: the root's `on` lines");
        assert_eq!(decoded.transitions, plan.transitions(), "{name}: the component transitions");
        assert_eq!(primer_plan::encode_plan(&decoded).as_deref(), Ok(built.plan.as_slice()), "{name}: decoded and written again, the same bytes");
        if !plan.tables().components.is_empty() {
            with_views += 1;
        }
    }
    assert!(built_names.contains(&"stillwater") && built_names.contains(&"connector"), "Stillwater and the connector build: {built_names:?}");
    assert!(with_views >= 10, "{with_views} fixture folders have views");
}
