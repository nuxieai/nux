//! CLI tests for external `.pr` declaration packages (`nux.toml` `[libraries]`
//! and `--lib <pkg>=<dir>`) across `nux check` and `nux build` (`UNIV-8656`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use nux_cli::{CLEAN, REFUSED, WRONG, run};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "nux-cli-extlibs-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn call(args: &[&str]) -> (i32, String) {
    let os_args: Vec<OsString> = args.iter().copied().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os_args, &mut out);
    (code, String::from_utf8(out).unwrap())
}

const ACME_ACCOUNT: &str = "\
shape Account
  id: string

resource client current_account: Account
source client lookup_tier(id: string): string
send client sync_badge(count: number)
";

const MAIN_USING_ACME: &str = "\
use Account, current_account, lookup_tier, sync_badge from \"acme/account\"

routes nav
  home \"/\"

event client started()

component App
  resource tier = lookup_tier(id=current_account.id)
  on started
    run
  action run
    sync_badge(count=1)
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Hi\" id=\"greeting\"
";

#[test]
fn check_and_build_resolve_nux_toml_libraries_and_surface_bundle_capabilities() {
    let tmp = TempDir::new("toml");
    let exp = tmp.path.join("exp");
    let lib_dir = exp.join("libs/acme");
    let out = tmp.path.join("dist.nux");
    fs::create_dir_all(&lib_dir).unwrap();
    fs::write(exp.join("main.pr"), MAIN_USING_ACME).unwrap();
    fs::write(
        exp.join("nux.toml"),
        "[experience]\nplatform = \"standalone\"\nbundle_id = \"com.acme.ext\"\n\n[libraries]\n\"acme\" = \"./libs/acme\"\n",
    )
    .unwrap();
    fs::write(lib_dir.join("account.pr"), ACME_ACCOUNT).unwrap();

    let (check_code, check_out) = call(&["check", exp.to_str().unwrap()]);
    assert_eq!(check_code, CLEAN, "check failed:\n{check_out}");

    let (build_code, build_out) = call(&[
        "build",
        exp.to_str().unwrap(),
        out.to_str().unwrap(),
        "--created-at",
        "2026-12-15T00:00:00Z",
    ]);
    assert_eq!(build_code, CLEAN, "build failed:\n{build_out}");

    let manifest_raw = fs::read_to_string(out.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
    assert_eq!(manifest["schema"], "nux.bundle.v2");
    assert_eq!(manifest["capabilities"]["libraries"], serde_json::json!(["acme/account"]));
    assert_eq!(
        manifest["capabilities"]["clientExterns"],
        serde_json::json!([
            { "kind": "send", "library": "acme/account", "name": "sync_badge" },
            { "kind": "source", "library": "acme/account", "name": "lookup_tier" }
        ])
    );
    assert_eq!(
        manifest["capabilities"]["requiredClientResources"],
        serde_json::json!([
            { "name": "current_account", "type": "shape" }
        ])
    );
}

#[test]
fn in_folder_prefix_named_library_dir_is_not_rejected_as_local_shadow() {
    let tmp = TempDir::new("same-prefix-dir");
    let exp = tmp.path.join("exp");
    let lib_dir = exp.join("acme");
    fs::create_dir_all(&lib_dir).unwrap();
    fs::write(exp.join("main.pr"), MAIN_USING_ACME).unwrap();
    fs::write(exp.join("nux.toml"), "[libraries]\n\"acme\" = \"./acme\"\n").unwrap();
    fs::write(lib_dir.join("account.pr"), ACME_ACCOUNT).unwrap();

    let (code, out) = call(&["check", exp.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "vendored `./acme` library dir must compile cleanly:\n{out}");

    // Overriding a vendored `./acme` prefix via `--lib acme=<other>` must keep
    // the original `./acme` directory excluded from local scanning so it does
    // not trip `file.library_path`.
    let alt_lib = tmp.path.join("alt_acme");
    fs::create_dir_all(&alt_lib).unwrap();
    fs::write(alt_lib.join("account.pr"), ACME_ACCOUNT).unwrap();
    let alt_flag = format!("acme={}", alt_lib.display());
    let (override_code, override_out) = call(&["check", exp.to_str().unwrap(), "--lib", &alt_flag]);
    assert_eq!(
        override_code, CLEAN,
        "overriding vendored `./acme` via --lib must keep `./acme` excluded:\n{override_out}"
    );

    let notes_dir = tmp.path.join("notes");
    fs::create_dir_all(&notes_dir).unwrap();
    let (note_code, note_out) = call(&[
        "note",
        exp.to_str().unwrap(),
        "uses vendored acme library",
        "--to",
        notes_dir.to_str().unwrap(),
    ]);
    assert_eq!(note_code, CLEAN, "nux note must resolve nux.toml libraries:\n{note_out}");
    let note_path = note_out.trim();
    let note_text = fs::read_to_string(note_path).expect("written note file");
    assert!(
        !note_text.contains("use.not_found"),
        "note must not record missing external library imports:\n{note_text}"
    );
}

#[test]
fn cli_lib_flag_overrides_nux_toml_and_validates_errors() {
    let tmp = TempDir::new("cli-override");
    let exp = tmp.path.join("exp");
    let old_lib = exp.join("libs/old");
    let new_lib = tmp.path.join("shared/acme");
    fs::create_dir_all(&old_lib).unwrap();
    fs::create_dir_all(&new_lib).unwrap();
    fs::write(exp.join("main.pr"), MAIN_USING_ACME).unwrap();
    fs::write(exp.join("nux.toml"), "[libraries]\n\"acme\" = \"./libs/old\"\n").unwrap();
    // `old_lib` lacks `account.pr`, while `--lib acme=<new_lib>` supplies it.
    fs::write(new_lib.join("account.pr"), ACME_ACCOUNT).unwrap();

    let (fail_code, _) = call(&["check", exp.to_str().unwrap()]);
    assert_eq!(fail_code, REFUSED);

    let lib_flag = format!("acme={}", new_lib.display());
    let (ok_code, ok_out) = call(&["check", exp.to_str().unwrap(), "--lib", &lib_flag]);
    assert_eq!(ok_code, CLEAN, "--lib override should succeed:\n{ok_out}");

    // Reserved prefixes & duplicate `--lib` for same prefix exit with code 2 (`WRONG`).
    for bad in ["nux=./x", "nuxie=./x", "bad/prefix=./x", "missing_equals"] {
        let (code, _) = call(&["check", exp.to_str().unwrap(), "--lib", bad]);
        assert_eq!(code, WRONG, "expected WRONG for --lib {bad}");
    }
    let (dup_code, _) = call(&[
        "check",
        exp.to_str().unwrap(),
        "--lib",
        &lib_flag,
        "--lib",
        &lib_flag,
    ]);
    assert_eq!(dup_code, WRONG);

    // Invalid server declaration inside external library renders source snippet cleanly.
    let bad_lib = tmp.path.join("bad_acme");
    fs::create_dir_all(&bad_lib).unwrap();
    fs::write(bad_lib.join("account.pr"), "send server sync_badge(count: number)\n").unwrap();
    let bad_flag = format!("acme={}", bad_lib.display());
    let (refused_code, refused_out) = call(&["check", exp.to_str().unwrap(), "--lib", &bad_flag]);
    assert_eq!(refused_code, REFUSED);
    assert!(
        refused_out.contains("library.declaration") && refused_out.contains("send server sync_badge"),
        "expected refusal with external library source line:\n{refused_out}"
    );
}
