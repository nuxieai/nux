//! Integration tests for standalone compile-time refusals, `--standalone` /
//! `--platform <standalone|nuxie>` flags, and `nux.toml` platform precedence
//! across `nux check`, `nux build`, and `nux note`.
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
    fn new(tag: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("TEST_TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let path = base.join(format!(
            "nux-standalone-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn write(&self, rel: &str, text: &str) {
        let at = self.path.join(rel);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, text).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn call(args: &[&str]) -> (i32, String) {
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os_args, &mut out);
    (code, String::from_utf8(out).expect("CLI output must be UTF-8"))
}

const CLOUD_LIB_MAIN: &str = "\
use track from \"nuxie/person\"

event client started()

component App
  on started
    go
  action go
    track(name=\"opened\")
    exit
";

const SERVER_DECL_MAIN: &str = "\
send sync_user(id: string)  needs server

event client started()

component App
  on started
    go
  action go
    sync_user(id=\"u1\")
    exit
";

const GOAL_MAIN: &str = "\
goal \"completed\" within 14d

event client started()

component App
  on started
    go
  action go
    exit
";

const AWAY_TASK_MAIN: &str = "\
use app from \"nux/app\"

event client started()

component App
  state armed = false
  state done = false
  on started
    arm
  task follow_up  when armed and not app.open
    after(1h, finish)
  action arm
    armed = true
  action finish
    done = true
";

const CLEAN_STANDALONE_MAIN: &str = "\
use device, open_link from \"nux/app\"
use Product, product from \"nux/store\"
use Profile, save_profile from \"acme/account\"

routes nav
  home \"/\"

resource greeting: string  needs client
event client started()

component App
  state count = 0  persist
  state armed = false
  resource annual = product(ios=\"annual\")

  on started
    open

  task finish_here  when armed  needs ui
    after(2s, done)

  action open
    armed = true
    nav = push(nav, path(\"home\"))

  action bump
    count = count + 1
    save_profile(profile=Profile(name=greeting))

  action done
    open_link(\"https://example.com\")
    exit

  view
    for e in stack(nav) key=e.id
      Home count=count bump=bump

component Home
  props
    count: number
    bump: action
  view
    column
      text `${count}` id=\"count\"
      button id=\"bump\" press=bump
        text \"Bump\"
";

const CLEAN_STANDALONE_TEST: &str = "\
test \"standalone experience runs offline\"
  given greeting = \"Ada\"
  event started
  expect text \"count\" == \"0\"
  tap \"bump\"
  expect text \"count\" == \"1\"
";

const ACME_ACCOUNT_LIB: &str = "\
shape Profile
  name: string

send save_profile(profile: Profile)  needs client
";

#[test]
fn check_and_build_report_all_four_standalone_refusals() {
    let cases = [
        ("platform_lib", CLOUD_LIB_MAIN, "standalone.platform_library"),
        ("server_decl", SERVER_DECL_MAIN, "standalone.server_declaration"),
        ("goal", GOAL_MAIN, "standalone.goal_requires_platform"),
        ("away_task", AWAY_TASK_MAIN, "standalone.server_only_task"),
    ];

    for (name, main, expected_id) in cases {
        let dir = TempDir::new(name);
        dir.write("main.pr", main);
        let dir_s = dir.path.to_str().unwrap();

        // Default (Nuxie) check compiles cleanly.
        let (code, out) = call(&["check", dir_s]);
        assert_eq!(code, CLEAN, "{name} should pass default Nuxie check: {out}");

        // `nux check --standalone --json` refuses with the canonical refusal ID.
        let (code, json_out) = call(&["check", dir_s, "--standalone", "--json"]);
        assert_eq!(code, REFUSED, "{name} must be refused with --standalone: {json_out}");
        let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        let ids: Vec<&str> = parsed["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["id"].as_str())
            .collect();
        assert_eq!(ids, vec![expected_id], "{name}: unexpected refusal ids in {json_out}");

        // `nux check --platform standalone` matches `--standalone`.
        let (code, text_out) = call(&["check", dir_s, "--platform", "standalone"]);
        assert_eq!(code, REFUSED, "{name} must be refused with --platform standalone: {text_out}");
        assert!(text_out.contains(expected_id), "{name}: missing {expected_id} in {text_out}");

        // `nux build --standalone` refuses and writes nothing.
        let out_dir = TempDir::new(&format!("{name}-out"));
        let target = out_dir.path.join("bundle");
        let (code, build_json) = call(&[
            "build",
            dir_s,
            target.to_str().unwrap(),
            "--standalone",
            "--json",
        ]);
        assert_eq!(code, REFUSED, "{name} build --standalone must refuse: {build_json}");
        assert!(!target.exists(), "{name} refused build must not create output dir");
        let build_parsed: serde_json::Value = serde_json::from_str(&build_json).unwrap();
        assert_eq!(build_parsed["refusals"][0]["id"].as_str(), Some(expected_id));

        // `nux build --archive` enforces the standalone gate even without `--standalone`.
        let archive_target = out_dir.path.join("exp.nux");
        let (code, archive_json) = call(&[
            "build",
            dir_s,
            archive_target.to_str().unwrap(),
            "--archive",
            "--json",
        ]);
        assert_eq!(code, REFUSED, "{name} build --archive must refuse: {archive_json}");
        assert!(!archive_target.exists(), "{name} refused archive must not be written");
        let archive_parsed: serde_json::Value = serde_json::from_str(&archive_json).unwrap();
        assert_eq!(archive_parsed["refusals"][0]["id"].as_str(), Some(expected_id));
    }
}

#[test]
fn platform_precedence_cli_overrides_nux_toml_and_bundle_always_gates() {
    let dir = TempDir::new("precedence");
    dir.write("main.pr", CLOUD_LIB_MAIN);
    dir.write("nux.toml", "[app]\nplatform = \"standalone\"\n");
    let dir_s = dir.path.to_str().unwrap();

    // 1. `nux.toml` `platform = "standalone"` gates `nux check` by default.
    let (code, out) = call(&["check", dir_s, "--json"]);
    assert_eq!(code, REFUSED, "{out}");
    let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["refusals"][0]["id"].as_str(), Some("standalone.platform_library"));

    // 2. CLI `--platform nuxie` overrides `nux.toml` `platform = "standalone"` in `nux check`.
    let (code, out) = call(&["check", dir_s, "--platform", "nuxie"]);
    assert_eq!(code, CLEAN, "--platform nuxie must override nux.toml: {out}");

    // 3. `nux note` honors `nux.toml` `platform = "standalone"`, and CLI `--platform` / `--standalone` overrides it.
    let notes_dir = TempDir::new("notes");
    let (code, note_out) = call(&[
        "note",
        dir_s,
        "standalone check refused cloud library",
        "--to",
        notes_dir.path.to_str().unwrap(),
    ]);
    assert_eq!(code, CLEAN, "{note_out}");
    let note_text = fs::read_to_string(note_out.trim()).unwrap();
    assert!(
        note_text.contains("standalone.platform_library"),
        "nux note must record standalone refusal from nux.toml: {note_text}"
    );
    let (code, note_nuxie_out) = call(&[
        "note",
        dir_s,
        "override standalone manifest with nuxie",
        "--platform",
        "nuxie",
        "--to",
        notes_dir.path.to_str().unwrap(),
    ]);
    assert_eq!(code, CLEAN, "{note_nuxie_out}");
    let note_nuxie_text = fs::read_to_string(note_nuxie_out.trim()).unwrap();
    assert!(
        !note_nuxie_text.contains("standalone.platform_library"),
        "nux note --platform nuxie must override nux.toml: {note_nuxie_text}"
    );

    // `nux note --standalone` also enforces standalone on a folder with no `nux.toml`.
    let no_toml_dir = TempDir::new("note-no-toml");
    no_toml_dir.write("main.pr", CLOUD_LIB_MAIN);
    let (code, note_standalone_out) = call(&[
        "note",
        no_toml_dir.path.to_str().unwrap(),
        "explicit standalone flag on note",
        "--standalone",
        "--to",
        notes_dir.path.to_str().unwrap(),
    ]);
    assert_eq!(code, CLEAN, "{note_standalone_out}");
    let note_standalone_text = fs::read_to_string(note_standalone_out.trim()).unwrap();
    assert!(
        note_standalone_text.contains("standalone.platform_library"),
        "nux note --standalone must capture standalone refusal without nux.toml: {note_standalone_text}"
    );

    // 4. `nux build` honors `nux.toml` `platform = "standalone"` by default (refusing cloud lib).
    let out_root = TempDir::new("prec-out");
    let default_out = out_root.path.join("default");
    let (code, out) = call(&["build", dir_s, default_out.to_str().unwrap(), "--json"]);
    assert_eq!(code, REFUSED, "{out}");
    assert!(!default_out.exists());

    // 5. CLI `--platform nuxie`, `--format delivery`, and `--experience <id>` all override
    //    `nux.toml`'s `platform = "standalone"` default to build a Nuxie Delivery publication.
    let delivery_out = out_root.path.join("delivery");
    let (code, out) = call(&[
        "build",
        dir_s,
        delivery_out.to_str().unwrap(),
        "--platform",
        "nuxie",
    ]);
    assert_eq!(code, CLEAN, "--platform nuxie build must succeed: {out}");
    let delivery_manifest = fs::read_to_string(delivery_out.join("manifest.json")).unwrap();
    assert!(
        delivery_manifest.contains("nuxie.nux-publication.v1"),
        "expected delivery manifest: {delivery_manifest}"
    );

    let explicit_delivery_out = out_root.path.join("explicit-delivery");
    let (code, out) = call(&[
        "build",
        dir_s,
        explicit_delivery_out.to_str().unwrap(),
        "--format",
        "delivery",
    ]);
    assert_eq!(code, CLEAN, "--format delivery must override standalone nux.toml: {out}");
    let explicit_delivery_manifest = fs::read_to_string(explicit_delivery_out.join("manifest.json")).unwrap();
    assert!(
        explicit_delivery_manifest.contains("nuxie.nux-publication.v1"),
        "expected delivery manifest: {explicit_delivery_manifest}"
    );

    let experience_out = out_root.path.join("experience-delivery");
    let (code, out) = call(&[
        "build",
        dir_s,
        experience_out.to_str().unwrap(),
        "--experience",
        "exp_123",
    ]);
    assert_eq!(code, CLEAN, "--experience must override standalone nux.toml: {out}");
    let experience_manifest = fs::read_to_string(experience_out.join("manifest.json")).unwrap();
    assert!(
        experience_manifest.contains("nuxie.nux-publication.v1"),
        "expected delivery manifest: {experience_manifest}"
    );

    // 6. `--format bundle` / `--archive` ALWAYS enforce standalone even when `nux.toml` sets `platform = "nuxie"`.
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    let bundle_out = out_root.path.join("bundle");
    let (code, out) = call(&[
        "build",
        dir_s,
        bundle_out.to_str().unwrap(),
        "--format",
        "bundle",
        "--json",
    ]);
    assert_eq!(code, REFUSED, "--format bundle must enforce standalone gate even with platform=nuxie in nux.toml: {out}");
    let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["refusals"][0]["id"].as_str(), Some("standalone.platform_library"));
}

#[test]
fn clean_standalone_project_checks_and_builds_bundle_and_archive() {
    let dir = TempDir::new("clean");
    dir.write(
        "nux.toml",
        "[app]\nplatform = \"standalone\"\nbundle_id = \"com.acme.offline\"\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n",
    );
    dir.write("libs/acme/nux.toml", "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n");
    dir.write("libs/acme/account.pr", ACME_ACCOUNT_LIB);
    dir.write("main.pr", CLEAN_STANDALONE_MAIN);
    dir.write("main.test.pr", CLEAN_STANDALONE_TEST);
    let dir_s = dir.path.to_str().unwrap();

    // `nux check` honors nux.toml standalone + external library and passes tests.
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(code, CLEAN, "{out}");

    // `nux build --standalone` writes a `nux.bundle.v2` directory with `mode = "standalone"`.
    let out_root = TempDir::new("clean-out");
    let bundle_dir = out_root.path.join("exp.nux");
    let (code, out) = call(&["build", dir_s, bundle_dir.to_str().unwrap(), "--standalone"]);
    assert_eq!(code, CLEAN, "{out}");
    let manifest_raw = fs::read_to_string(bundle_dir.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
    assert_eq!(manifest["schema"].as_str(), Some("nux.bundle.v2"));
    assert_eq!(manifest["mode"].as_str(), Some("standalone"));
    assert_eq!(manifest["bundleId"].as_str(), Some("com.acme.offline"));

    // `nux build --archive` packs a deterministic `.nux` archive.
    let archive_file = out_root.path.join("exp-packed.nux");
    let (code, out) = call(&["build", dir_s, archive_file.to_str().unwrap(), "--archive"]);
    assert_eq!(code, CLEAN, "{out}");
    assert!(archive_file.is_file());
}

#[test]
fn conflicting_or_invalid_platform_flags_exit_wrong() {
    let dir = TempDir::new("flags");
    dir.write("main.pr", "component App\n");
    let dir_s = dir.path.to_str().unwrap();
    let out_root = TempDir::new("flags-out");
    let out_s = out_root.path.join("out").to_str().unwrap().to_owned();

    let invalid_invocations: &[&[&str]] = &[
        &["check", dir_s, "--standalone", "--standalone"],
        &["check", dir_s, "--standalone", "--platform", "nuxie"],
        &["check", dir_s, "--standalone", "--platform", "standalone"],
        &["check", dir_s, "--platform", "bogus"],
        &["check", dir_s, "--platform"],
        &["check", dir_s, "--platform", "standalone", "--platform", "nuxie"],
        &["build", dir_s, &out_s, "--standalone", "--standalone"],
        &["build", dir_s, &out_s, "--standalone", "--platform", "nuxie"],
        &["build", dir_s, &out_s, "--standalone", "--platform", "standalone"],
        &["build", dir_s, &out_s, "--platform", "bogus"],
        &["build", dir_s, &out_s, "--platform"],
        &["build", dir_s, &out_s, "--platform", "nuxie", "--format", "bundle"],
        &["build", dir_s, &out_s, "--platform", "nuxie", "--archive"],
        &["build", dir_s, &out_s, "--platform", "nuxie", "--bundle-id", "com.acme.app"],
        &["build", dir_s, &out_s, "--standalone", "--format", "delivery"],
        &["build", dir_s, &out_s, "--standalone", "--experience", "exp_1"],
        &["build", dir_s, &out_s, "--platform", "standalone", "--format", "delivery"],
        &["build", dir_s, &out_s, "--platform", "standalone", "--experience", "exp_1"],
        &["note", dir_s, "msg", "--standalone", "--standalone"],
        &["note", dir_s, "msg", "--standalone", "--platform", "nuxie"],
        &["note", dir_s, "msg", "--platform", "bogus"],
        &["note", dir_s, "msg", "--platform"],
    ];

    for args in invalid_invocations {
        let (code, out) = call(args);
        assert_eq!(
            code, WRONG,
            "invocation {args:?} must exit WRONG (2), got {code}: {out}"
        );
    }
}

#[test]
fn editor_panel_catalog_checks_builds_web_dom_and_enforces_budgets_and_delivery() {
    let dir = TempDir::new("editor-panel");
    dir.write(
        "nux.toml",
        r#"[app]
root = "main"
bundle_id = "ai.nuxie.editor.slice"
platform = "standalone"
catalog = "standalone"
budget = "desktop"

[host]
hatches = true

[dependencies]
"nuxie-kit" = "./libs/nuxie-kit"

[modules]
"nuxie-canvas" = { web = "./modules/canvas.ts", apple = "NuxieCanvasModule" }
"#,
    );
    dir.write(
        "libs/nuxie-kit/nux.toml",
        "[lib]\nname = \"nuxie-kit\"\nversion = \"1.0.0\"\n",
    );
    dir.write(
        "libs/nuxie-kit/theme.pr",
        r#"theme
  ink = #f5f5f5
  surface = #18181b

style pill
  padding=8
  border-radius=10
  background-color="surface"
"#,
    );
    dir.write(
        "libs/nuxie-kit/controls.pr",
        r#"use pill from "nuxie-kit/theme"

component PillLabel
  props
    text_value: string
  view
    box class=pill
      text text_value color="ink"
"#,
    );
    dir.write(
        "main.pr",
        r#"use PillLabel from "nuxie-kit/controls"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      PillLabel text_value="Ready"
"#,
    );
    let dir_s = dir.path.to_str().unwrap();

    // 1. `nux check` accepts `catalog = "standalone"`, `[host]`, `[modules]`, and UI-kit `[libraries]`.
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(code, CLEAN, "editor-panel nux check failed:\n{out}");

    // 2. `nux build --web-dom` defaults to `nux.bundle.v2` (standalone) and writes `web-dom/`.
    let out_root = TempDir::new("editor-panel-out");
    let bundle_dir = out_root.path.join("app.nux");
    let (code, out) = call(&["build", dir_s, bundle_dir.to_str().unwrap(), "--web-dom"]);
    assert_eq!(code, CLEAN, "editor-panel nux build --web-dom failed:\n{out}");
    let manifest_raw = fs::read_to_string(bundle_dir.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
    assert_eq!(manifest["schema"].as_str(), Some("nux.bundle.v2"));
    assert_eq!(manifest["bundleId"].as_str(), Some("ai.nuxie.editor.slice"));
    assert!(bundle_dir.join("web-dom").is_dir());

    // 3. Delivery format, `--experience`, and `--platform nuxie` are refused for `editor-panel`.
    let delivery_dir = out_root.path.join("delivery");
    let delivery_s = delivery_dir.to_str().unwrap();
    for args in [
        &["build", dir_s, delivery_s, "--format", "delivery"][..],
        &["build", dir_s, delivery_s, "--experience", "exp_123"][..],
        &["build", dir_s, delivery_s, "--platform", "nuxie"][..],
        &["check", dir_s, "--platform", "nuxie"][..],
        &["note", dir_s, "app note", "--platform", "nuxie"][..],
    ] {
        let (code, out) = call(args);
        assert_eq!(
            code, WRONG,
            "editor-panel invocation {args:?} must exit WRONG (2), got {code}: {out}"
        );
    }

    // 4. UI-kit `[libraries]` work universally even under default standalone-client / customer-cloud catalogs.
    dir.write(
        "nux.toml",
        "[app]\nplatform = \"standalone\"\n\n[dependencies]\n\"nuxie-kit\" = \"./libs/nuxie-kit\"\n",
    );
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(
        code, CLEAN,
        "universal Primer must accept UI-kit component/style/theme libraries under standalone-client:\n{out}"
    );

    // 5. Legacy `profile = "app"` is rejected as an unknown key.
    dir.write("nux.toml", "[app]\nprofile = \"app\"\n");
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(
        code, WRONG,
        "legacy profile = \"app\" must exit WRONG (2), got {code}:\n{out}"
    );

    // 6. Desktop budget applies raised PlanLimits end-to-end across `nux check` and
    //    `nux build --web-dom` (9-level nested component tree exceeds mobile cap of 8).
    let deep_dir = TempDir::new("desktop-budget-deep");
    let mut deep_src = String::from("routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      L0\n\n");
    for i in 0..9 {
        deep_src.push_str(&format!(
            "component L{i}\n  view\n    column\n      L{}\n\n",
            i + 1
        ));
    }
    deep_src.push_str("component L9\n  view\n    text \"Deep\"\n");
    deep_dir.write("main.pr", &deep_src);
    deep_dir.write(
        "nux.toml",
        "[app]\ncatalog = \"standalone\"\nbudget = \"desktop\"\n",
    );
    let deep_s = deep_dir.path.to_str().unwrap();

    let (code, out) = call(&["check", deep_s]);
    assert_eq!(code, CLEAN, "9-level deep tree must pass nux check under desktop budget:\n{out}");

    let deep_out = out_root.path.join("deep-app.nux");
    let (code, out) = call(&["build", deep_s, deep_out.to_str().unwrap(), "--web-dom"]);
    assert_eq!(code, CLEAN, "9-level deep tree must pass nux build --web-dom under desktop budget:\n{out}");
    assert!(deep_out.join("web-dom/bundle.mjs").is_file());

    // Under default mobile budget, the same 9-level tree is refused (`limit.plan`).
    deep_dir.write("nux.toml", "[app]\nplatform = \"standalone\"\n");
    let (code, out) = call(&["check", deep_s]);
    assert_eq!(code, REFUSED, "9-level deep tree must still be refused under mobile budget:\n{out}");
}

#[test]
fn sandboxed_catalog_enforces_capabilities_required_in_nux_toml_and_manifest() {
    let dir = TempDir::new("sandboxed-caps");
    dir.write(
        "libs/ops/nux.toml",
        "[lib]\nname = \"ops\"\nversion = \"1.0.0\"\n",
    );
    dir.write(
        "libs/ops/tools.pr",
        r#"shape Result
  ok: boolean

source status(): Result  needs ops.read
"#,
    );
    dir.write(
        "main.pr",
        r#"use Result, status from "ops/tools"

event client opened()

component App
  resource current = status()
  on opened
    done
  action done
    exit
"#,
    );
    // 1. Omitted `[capabilities]` under `catalog = "sandboxed"` fails closed with `capability.undeclared`.
    dir.write(
        "nux.toml",
        r#"[app]
catalog = "sandboxed"

[dependencies]
ops = "./libs/ops"
"#,
    );
    let dir_s = dir.path.to_str().unwrap();
    let (code, out) = call(&["check", dir_s, "--json"]);
    assert_eq!(code, REFUSED, "missing capability must refuse check:\n{out}");
    assert!(out.contains("capability.undeclared"), "expected capability.undeclared:\n{out}");

    // 2. Declaring `ops.read` in `[capabilities].required` passes `nux check` and writes `requiredCapabilities` into `nux.bundle.v2`.
    dir.write(
        "nux.toml",
        r#"[app]
bundle_id = "com.acme.sandboxed"
catalog = "sandboxed"

[capabilities]
required = ["ops.read"]

[dependencies]
ops = "./libs/ops"
"#,
    );
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(code, CLEAN, "declared capability should pass check:\n{out}");

    let out_root = TempDir::new("sandboxed-caps-out");
    let bundle_dir = out_root.path.join("tool.nux");
    let (code, out) = call(&["build", dir_s, bundle_dir.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "sandboxed build failed:\n{out}");
    let manifest_bytes = fs::read(bundle_dir.join("manifest.json")).unwrap();
    let parsed = nux_bundle_verify::parse_manifest(&manifest_bytes).expect("parse manifest");
    assert_eq!(parsed.required_capabilities, vec!["ops.read"]);
    assert_eq!(parsed.libraries, vec!["ops/tools"]);
}

#[test]
fn init_nuxie_scaffolds_cloud_experience_and_check_accepts_targets_and_strict_media() {
    let tmp = TempDir::new("nuxie-init-targets-media");
    let exp_dir = tmp.path.join("paywall");
    let exp_s = exp_dir.to_str().unwrap();

    // 1. `nux init --nuxie` emits `platform = "nuxie"` with omitted targets.
    let (code, out) = call(&["init", exp_s, "--nuxie", "--json"]);
    assert_eq!(code, CLEAN, "nux init --nuxie failed:\n{out}");
    let init_json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(init_json["platform"].as_str(), Some("nuxie"));
    let toml_text = fs::read_to_string(exp_dir.join("nux.toml")).unwrap();
    assert!(toml_text.contains("platform = \"nuxie\""), "{toml_text}");

    // Combining `--nuxie` and `--platform` is rejected.
    let (code, _) = call(&["init", exp_s, "--nuxie", "--platform", "standalone", "--force"]);
    assert_eq!(code, WRONG);

    // 2. `nux check` passes with omitted targets and with explicit `[experience].targets`.
    let (code, out) = call(&["check", exp_s]);
    assert_eq!(code, CLEAN, "{out}");
    fs::write(
        exp_dir.join("nux.toml"),
        "[app]\nroot = \"main\"\nplatform = \"nuxie\"\ntargets = [\"ios:apple_app_store\", \"web:web\"]\n",
    )
    .unwrap();
    let (code, out) = call(&["check", exp_s]);
    assert_eq!(code, CLEAN, "nux check with valid targets failed:\n{out}");

    // Invalid target pair in `nux.toml` fails `nux check` cleanly.
    fs::write(
        exp_dir.join("nux.toml"),
        "[app]\nroot = \"main\"\nplatform = \"nuxie\"\ntargets = [\"ios:google_play\"]\n",
    )
    .unwrap();
    let (code, out) = call(&["check", exp_s]);
    assert_eq!(code, WRONG, "invalid target pair must fail nux check:\n{out}");

    // 3. `nux check` passes by default with unresolved `nuxie/media`, while
    //    `nux check --strict-media` fails with exit 1 and reports `missing_media`.
    let media_dir = TempDir::new("strict-media-check");
    media_dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    media_dir.write(
        "main.pr",
        r#"use picture from "nuxie/media"

routes nav
  home "/"

event client opened()

component App
  resource hero = picture(model="nano-banana-2", prompt="a calm mountain lake at sunrise")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home art=hero.address

component Home
  props
    art: string

  view
    column
      image art width=300 height=200
"#,
    );
    let media_s = media_dir.path.to_str().unwrap();

    let (code, out) = call(&["check", media_s]);
    assert_eq!(code, CLEAN, "default nux check must pass with unresolved cloud media:\n{out}");

    let (code, out_strict_text) = call(&["check", media_s, "--strict-media"]);
    assert_eq!(code, REFUSED, "--strict-media must fail when media is unresolved:\n{out_strict_text}");
    assert!(out_strict_text.contains("missing media:"), "{out_strict_text}");
    assert!(out_strict_text.contains("main.pr"), "{out_strict_text}");

    let (code, out_strict_json) = call(&["check", media_s, "--strict-media", "--json"]);
    assert_eq!(code, REFUSED, "--strict-media --json must fail:\n{out_strict_json}");
    let parsed: serde_json::Value = serde_json::from_str(&out_strict_json).unwrap();
    let missing = parsed["missing_media"].as_array().expect("missing_media array");
    assert_eq!(missing.len(), 1, "{out_strict_json}");
    assert_eq!(missing[0]["key"].as_str(), Some("hero"));
    assert_eq!(missing[0]["file"].as_str(), Some("main.pr"));
    assert_eq!(missing[0]["kind"].as_str(), Some("picture"));

    // 4. Video step resolved in `.nuxie/media/` that renders `clip.poster` without
    //    a poster picture must fail `nux check --strict-media` as a missing video poster.
    let video_dir = TempDir::new("strict-media-missing-poster");
    let video_src = r#"use video from "nuxie/media"

routes nav
  home "/"

event client opened()

component App
  resource clip = video(model="veo-3.1-fast", prompt="gentle waves at dusk")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home clip=clip.address poster=clip.poster

component Home
  props
    clip: string
    poster: string

  view
    column
      video clip poster=poster width=320 height=180
"#;
    video_dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    video_dir.write("main.pr", video_src);

    // Derive the exact compiler recipe hash for `clip`.
    let compiled = primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header: primer_compile::Header { app: "app", experience: "test", version: 1 },
        files: &[("main.pr", video_src)],
        assets: &[],
        drawings: &[],
    });
    let recipe = match compiled {
        primer_folder::Compiled::Built(built) => built.media_steps[0].recipe.clone(),
        primer_folder::Compiled::Refused(refused) => panic!("video fixture refused: {}", refused.json()),
    };

    // Build a minimal valid MP4 container (ftyp + moov/trak/tkhd+mdia/hdlr=vide).
    let mp4_box = |kind: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend(u32::try_from(8 + body.len()).unwrap().to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out
    };
    let mut tkhd_body = vec![0u8; 84];
    tkhd_body[40..44].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd_body[56..60].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd_body[72..76].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    tkhd_body[76..80].copy_from_slice(&(320u32 << 16).to_be_bytes());
    tkhd_body[80..84].copy_from_slice(&(180u32 << 16).to_be_bytes());
    let mut hdlr_body = vec![0u8; 12];
    hdlr_body[8..12].copy_from_slice(b"vide");
    let mut trak_body = mp4_box(b"tkhd", &tkhd_body);
    trak_body.extend(mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr_body)));
    let mut mp4_bytes = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isom");
    mp4_bytes.extend(mp4_box(b"moov", &mp4_box(b"trak", &trak_body)));

    let video_hash = nux_bundle_verify::sha256_hex(&mp4_bytes);
    let media_asset_rel = format!(".nuxie/media/{video_hash}.mp4");
    let media_asset_full = video_dir.path.join(&media_asset_rel);
    fs::create_dir_all(media_asset_full.parent().unwrap()).unwrap();
    fs::write(&media_asset_full, &mp4_bytes).unwrap();
    video_dir.write(
        "media.lock",
        &format!(
            "{{\"schema\":\"nuxie.media-lock.v1\",\"entries\":{{{}: {{\"chosen\":\"sha256:{video_hash}\",\"contentType\":\"video/mp4\"}}}}}}\n",
            serde_json::to_string(&recipe).unwrap()
        ),
    );

    let video_s = video_dir.path.to_str().unwrap();
    let (code, out_poster_json) = call(&["check", video_s, "--strict-media", "--json"]);
    assert_eq!(code, REFUSED, "--strict-media must fail when drawn video poster is missing:\n{out_poster_json}");
    let parsed_poster: serde_json::Value = serde_json::from_str(&out_poster_json).unwrap();
    let missing_poster = parsed_poster["missing_media"].as_array().expect("missing_media array");
    assert_eq!(missing_poster.len(), 1, "{out_poster_json}");
    assert_eq!(missing_poster[0]["key"].as_str(), Some("clip"));
    assert_eq!(missing_poster[0]["file"].as_str(), Some("main.pr"));
    assert_eq!(missing_poster[0]["kind"].as_str(), Some("video poster"));
    let poster_missing_steps = parsed_poster["media_steps"]
        .as_array()
        .expect("media_steps still emitted on --strict-media refusal");
    assert_eq!(poster_missing_steps.len(), 1, "{out_poster_json}");
    assert_eq!(poster_missing_steps[0]["kind"].as_str(), Some("video"));
    assert!(poster_missing_steps[0]["step"].is_null());
    assert_eq!(
        poster_missing_steps[0]["chosen"].as_str(),
        Some(format!("sha256:{video_hash}").as_str())
    );
    assert_eq!(poster_missing_steps[0]["address"].as_str(), Some(media_asset_rel.as_str()));
    assert_eq!(poster_missing_steps[0]["width"].as_u64(), Some(320));
    assert_eq!(poster_missing_steps[0]["height"].as_u64(), Some(180));
    assert_eq!(poster_missing_steps[0]["bytes"].as_u64(), Some(mp4_bytes.len() as u64));
    assert_eq!(
        poster_missing_steps[0]["poster"].as_str(),
        Some(format!("{media_asset_rel}.poster.jpg").as_str())
    );
    assert_eq!(poster_missing_steps[0]["poster_width"].as_u64(), Some(0));
    assert_eq!(poster_missing_steps[0]["poster_height"].as_u64(), Some(0));
    assert_eq!(poster_missing_steps[0]["poster_bytes"].as_u64(), Some(0));

    // Adding a valid local `.mp4.poster.jpg` resolves the poster so `--strict-media` passes.
    let mut jpeg_bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    jpeg_bytes.extend(180u16.to_be_bytes());
    jpeg_bytes.extend(320u16.to_be_bytes());
    jpeg_bytes.extend([0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9]);
    let poster_full = video_dir.path.join(format!("{media_asset_rel}.poster.jpg"));
    fs::write(&poster_full, &jpeg_bytes).unwrap();
    let (code, out_poster_ok) = call(&["check", video_s, "--strict-media", "--json"]);
    assert_eq!(code, CLEAN, "--strict-media must pass once video poster is resolved:\n{out_poster_ok}");
    let parsed_ok: serde_json::Value = serde_json::from_str(&out_poster_ok).unwrap();
    assert_eq!(parsed_ok["missing_media"].as_array().map(Vec::len), Some(0), "{out_poster_ok}");
    let video_steps = parsed_ok["media_steps"].as_array().expect("video media_steps array");
    assert_eq!(video_steps.len(), 1, "{out_poster_ok}");
    assert_eq!(video_steps[0]["kind"].as_str(), Some("video"));
    assert!(video_steps[0]["step"].is_null());
    assert_eq!(video_steps[0]["chosen"].as_str(), Some(format!("sha256:{video_hash}").as_str()));
    assert_eq!(video_steps[0]["address"].as_str(), Some(media_asset_rel.as_str()));
    assert_eq!(video_steps[0]["width"].as_u64(), Some(320));
    assert_eq!(video_steps[0]["height"].as_u64(), Some(180));
    assert_eq!(video_steps[0]["bytes"].as_u64(), Some(mp4_bytes.len() as u64));
    assert_eq!(
        video_steps[0]["poster"].as_str(),
        Some(format!("{media_asset_rel}.poster.jpg").as_str())
    );
    assert_eq!(video_steps[0]["poster_width"].as_u64(), Some(320));
    assert_eq!(video_steps[0]["poster_height"].as_u64(), Some(180));
    assert_eq!(video_steps[0]["poster_bytes"].as_u64(), Some(jpeg_bytes.len() as u64));
    assert_eq!(video_steps[0]["seconds"].as_f64(), Some(0.0));
}

#[test]
fn check_json_exposes_media_steps_and_tracks_lock_resolution_and_invalidation() {
    let png_bytes = |width: u32, height: u32, tag: u8| -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(13u32.to_be_bytes());
        bytes.extend(b"IHDR");
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes.extend([tag; 16]);
        bytes
    };

    let dir = TempDir::new("check-media-steps-json");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "media.pr",
        "\
use picture, Picture from \"nuxie/media\"

shape BaseSettings
  aspect_ratio: string

shape DerivedRefs
  source: string

source hero_chain(): Picture  needs server
  let base = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"mountain lake at sunrise\", settings=BaseSettings(aspect_ratio=\"16:9\"))
  let derived = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"watercolor painting\", references=DerivedRefs(source=base.address))
  derived
",
    );
    dir.write(
        "main.pr",
        "\
use hero_chain from \"media\"

routes nav
  home \"/\"

event client opened()

component App
  resource hero = hero_chain()

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home(art=hero.address)

component Home
  props
    art: string

  view
    column
      image art id=\"hero\" width=320 height=180
",
    );
    dir.write(
        "main.test.pr",
        "\
test \"runs on deterministic stand-in media even when media.lock resolves\"
  event opened
  expect route home
  expect has \"hero\"
  expect state hero.address == \"media/hero/derived\"
  expect state hero.width == 0
  expect state hero.height == 0
",
    );
    let folder = dir.path.to_str().unwrap();

    // 1. Unresolved 2-step chained graph emits exact evaluated `media_steps`.
    let (code, out_initial) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "initial check failed:\n{out_initial}");
    let parsed_initial: serde_json::Value = serde_json::from_str(&out_initial).unwrap();
    let steps_initial = parsed_initial["media_steps"].as_array().expect("media_steps array");
    assert_eq!(steps_initial.len(), 2, "{out_initial}");

    let base_initial = &steps_initial[0];
    let derived_initial = &steps_initial[1];

    let mut expected_base_settings = std::collections::BTreeMap::new();
    expected_base_settings.insert(
        "aspect_ratio".to_owned(),
        primer_compile::MediaSetting::Text("16:9".to_owned()),
    );
    let expected_base_recipe = primer_compile::picture_recipe(
        "xai/grok-imagine-image-2.0",
        &expected_base_settings,
        Some("mountain lake at sunrise"),
        &[],
    );
    let expected_base_rev_unresolved = primer_compile::picture_revision(&expected_base_recipe, None);

    assert_eq!(base_initial["key"].as_str(), Some("hero/base"));
    assert_eq!(base_initial["resource"].as_str(), Some("hero"));
    assert_eq!(base_initial["step"].as_str(), Some("base"));
    assert_eq!(base_initial["kind"].as_str(), Some("picture"));
    assert_eq!(base_initial["file"].as_str(), Some("media.pr"));
    assert_eq!(base_initial["line"].as_u64(), Some(10));
    assert_eq!(base_initial["model"].as_str(), Some("xai/grok-imagine-image-2.0"));
    assert_eq!(base_initial["prompt"].as_str(), Some("mountain lake at sunrise"));
    assert_eq!(base_initial["settings"], serde_json::json!({ "aspect_ratio": "16:9" }));
    assert_eq!(base_initial["references"], serde_json::json!([]));
    assert_eq!(base_initial["recipe"].as_str(), Some(expected_base_recipe.as_str()));
    assert_eq!(base_initial["revision"].as_str(), Some(expected_base_rev_unresolved.as_str()));
    assert!(base_initial["chosen"].is_null());
    assert_eq!(base_initial["address"].as_str(), Some("media/hero/base"));
    assert_eq!(base_initial["width"].as_u64(), Some(0));
    assert_eq!(base_initial["height"].as_u64(), Some(0));
    assert_eq!(base_initial["bytes"].as_u64(), Some(0));
    assert!(base_initial["poster"].is_null());
    assert_eq!(base_initial["poster_width"].as_u64(), Some(0));
    assert_eq!(base_initial["poster_height"].as_u64(), Some(0));
    assert_eq!(base_initial["poster_bytes"].as_u64(), Some(0));
    assert_eq!(base_initial["seconds"].as_f64(), Some(0.0));

    let expected_derived_recipe_unresolved = primer_compile::picture_recipe(
        "xai/grok-imagine-image-2.0",
        &std::collections::BTreeMap::new(),
        Some("watercolor painting"),
        &[primer_compile::MediaReference {
            field: "source".to_owned(),
            from_step: "hero/base".to_owned(),
            from_revision: expected_base_rev_unresolved.clone(),
        }],
    );
    let expected_derived_rev_unresolved =
        primer_compile::picture_revision(&expected_derived_recipe_unresolved, None);

    assert_eq!(derived_initial["key"].as_str(), Some("hero/derived"));
    assert_eq!(derived_initial["resource"].as_str(), Some("hero"));
    assert_eq!(derived_initial["step"].as_str(), Some("derived"));
    assert_eq!(derived_initial["kind"].as_str(), Some("picture"));
    assert_eq!(derived_initial["file"].as_str(), Some("media.pr"));
    assert_eq!(derived_initial["line"].as_u64(), Some(11));
    assert_eq!(derived_initial["model"].as_str(), Some("xai/grok-imagine-image-2.0"));
    assert_eq!(derived_initial["prompt"].as_str(), Some("watercolor painting"));
    assert_eq!(derived_initial["settings"], serde_json::json!({}));
    assert_eq!(
        derived_initial["references"],
        serde_json::json!([{
            "field": "source",
            "from_step": "hero/base",
            "from_revision": expected_base_rev_unresolved,
        }])
    );
    assert_eq!(
        derived_initial["recipe"].as_str(),
        Some(expected_derived_recipe_unresolved.as_str())
    );
    assert_eq!(
        derived_initial["revision"].as_str(),
        Some(expected_derived_rev_unresolved.as_str())
    );
    assert!(derived_initial["chosen"].is_null());
    assert_eq!(derived_initial["address"].as_str(), Some("media/hero/derived"));

    // 2. Resolving step 1 in `media.lock` + `.nuxie/media/<hash>.png` reports real
    //    step 1 metadata and updates step 2's `references[0].from_revision` and `recipe`.
    let base_a_bytes = png_bytes(640, 360, 0x11);
    let base_a_hash = nux_bundle_verify::sha256_hex(&base_a_bytes);
    let base_a_chosen = format!("sha256:{base_a_hash}");
    let base_a_rel = format!(".nuxie/media/{base_a_hash}.png");
    let base_a_full = dir.path.join(&base_a_rel);
    fs::create_dir_all(base_a_full.parent().unwrap()).unwrap();
    fs::write(&base_a_full, &base_a_bytes).unwrap();
    let lock_json = |entries: &[(&str, serde_json::Value)]| -> String {
        let mut map = serde_json::Map::new();
        for (recipe, value) in entries {
            map.insert((*recipe).to_owned(), value.clone());
        }
        serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": map,
        })
        .to_string()
    };

    dir.write(
        "media.lock",
        &lock_json(&[(
            &expected_base_recipe,
            serde_json::json!({
                "chosen": base_a_chosen,
                "made": [base_a_chosen],
                "contentType": "image/png"
            }),
        )]),
    );

    let (code, out_step1) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "check with resolved step 1 failed:\n{out_step1}");
    let parsed_step1: serde_json::Value = serde_json::from_str(&out_step1).unwrap();
    let steps_after_1 = parsed_step1["media_steps"].as_array().expect("media_steps array");
    assert_eq!(steps_after_1.len(), 2, "{out_step1}");

    let base_rev_a = primer_compile::picture_revision(&expected_base_recipe, Some(&base_a_chosen));
    assert_eq!(steps_after_1[0]["recipe"].as_str(), Some(expected_base_recipe.as_str()));
    assert_eq!(steps_after_1[0]["revision"].as_str(), Some(base_rev_a.as_str()));
    assert_eq!(steps_after_1[0]["chosen"].as_str(), Some(base_a_chosen.as_str()));
    assert_eq!(steps_after_1[0]["address"].as_str(), Some(base_a_rel.as_str()));
    assert_eq!(steps_after_1[0]["width"].as_u64(), Some(640));
    assert_eq!(steps_after_1[0]["height"].as_u64(), Some(360));
    assert_eq!(steps_after_1[0]["bytes"].as_u64(), Some(base_a_bytes.len() as u64));

    let derived_recipe_a = steps_after_1[1]["recipe"].as_str().unwrap().to_owned();
    assert_ne!(derived_recipe_a, expected_derived_recipe_unresolved);
    assert_eq!(
        steps_after_1[1]["references"][0]["from_revision"].as_str(),
        Some(base_rev_a.as_str())
    );
    assert!(steps_after_1[1]["chosen"].is_null());

    // 3. Resolve step 2 under variation A, then switch step 1's `chosen` to a second
    //    variation in `made` and verify step 2 is invalidated (`recipe` changes and
    //    `chosen` becomes `null`).
    let derived_a_bytes = png_bytes(512, 288, 0x22);
    let derived_a_hash = nux_bundle_verify::sha256_hex(&derived_a_bytes);
    let derived_a_chosen = format!("sha256:{derived_a_hash}");
    let derived_a_rel = format!(".nuxie/media/{derived_a_hash}.png");
    fs::write(dir.path.join(&derived_a_rel), &derived_a_bytes).unwrap();
    dir.write(
        "media.lock",
        &lock_json(&[
            (
                &expected_base_recipe,
                serde_json::json!({
                    "chosen": base_a_chosen,
                    "made": [base_a_chosen],
                    "contentType": "image/png"
                }),
            ),
            (
                &derived_recipe_a,
                serde_json::json!({
                    "chosen": derived_a_chosen,
                    "made": [derived_a_chosen],
                    "contentType": "image/png"
                }),
            ),
        ]),
    );

    let (code, out_both) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "check with both steps resolved failed:\n{out_both}");
    let parsed_both: serde_json::Value = serde_json::from_str(&out_both).unwrap();
    let steps_both = parsed_both["media_steps"].as_array().expect("media_steps array");
    assert_eq!(steps_both[1]["chosen"].as_str(), Some(derived_a_chosen.as_str()));
    assert_eq!(steps_both[1]["address"].as_str(), Some(derived_a_rel.as_str()));
    assert_eq!(steps_both[1]["width"].as_u64(), Some(512));
    assert_eq!(steps_both[1]["height"].as_u64(), Some(288));
    assert_eq!(steps_both[1]["bytes"].as_u64(), Some(derived_a_bytes.len() as u64));

    let base_b_bytes = png_bytes(800, 450, 0x33);
    let base_b_hash = nux_bundle_verify::sha256_hex(&base_b_bytes);
    let base_b_chosen = format!("sha256:{base_b_hash}");
    let base_b_rel = format!(".nuxie/media/{base_b_hash}.png");
    fs::write(dir.path.join(&base_b_rel), &base_b_bytes).unwrap();
    dir.write(
        "media.lock",
        &lock_json(&[
            (
                &expected_base_recipe,
                serde_json::json!({
                    "chosen": base_b_chosen,
                    "made": [base_a_chosen, base_b_chosen],
                    "contentType": "image/png"
                }),
            ),
            (
                &derived_recipe_a,
                serde_json::json!({
                    "chosen": derived_a_chosen,
                    "made": [derived_a_chosen],
                    "contentType": "image/png"
                }),
            ),
        ]),
    );

    let (code, out_switched) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "check after switching base chosen failed:\n{out_switched}");
    let parsed_switched: serde_json::Value = serde_json::from_str(&out_switched).unwrap();
    let steps_switched = parsed_switched["media_steps"].as_array().expect("media_steps array");
    let base_rev_b = primer_compile::picture_revision(&expected_base_recipe, Some(&base_b_chosen));
    assert_ne!(base_rev_b, base_rev_a);
    assert_eq!(steps_switched[0]["chosen"].as_str(), Some(base_b_chosen.as_str()));
    assert_eq!(steps_switched[0]["revision"].as_str(), Some(base_rev_b.as_str()));
    assert_eq!(steps_switched[0]["address"].as_str(), Some(base_b_rel.as_str()));
    assert_eq!(steps_switched[0]["width"].as_u64(), Some(800));
    assert_eq!(steps_switched[0]["height"].as_u64(), Some(450));
    assert_eq!(steps_switched[0]["bytes"].as_u64(), Some(base_b_bytes.len() as u64));

    assert_eq!(
        steps_switched[1]["references"][0]["from_revision"].as_str(),
        Some(base_rev_b.as_str())
    );
    assert_ne!(steps_switched[1]["recipe"].as_str(), Some(derived_recipe_a.as_str()));
    assert!(steps_switched[1]["chosen"].is_null());
    assert_eq!(steps_switched[1]["address"].as_str(), Some("media/hero/derived"));
    assert_eq!(steps_switched[1]["width"].as_u64(), Some(0));
    assert_eq!(steps_switched[1]["height"].as_u64(), Some(0));
    assert_eq!(steps_switched[1]["bytes"].as_u64(), Some(0));

    // 4. Experiences without `nuxie/media` omit `media_steps` completely.
    let plain_dir = TempDir::new("check-plain-no-media-steps");
    plain_dir.write(
        "main.pr",
        "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"hello\"
",
    );
    let (code, out_plain) = call(&["check", plain_dir.path.to_str().unwrap(), "--json"]);
    assert_eq!(code, CLEAN, "plain check failed:\n{out_plain}");
    let parsed_plain: serde_json::Value = serde_json::from_str(&out_plain).unwrap();
    assert!(
        parsed_plain.as_object().unwrap().get("media_steps").is_none(),
        "non-media experience must omit media_steps:\n{out_plain}"
    );
    assert!(!out_plain.contains("\"media_steps\""), "{out_plain}");
}

#[test]
fn check_warns_on_web_only_constructs_for_native_only_targets() {
    let dir = TempDir::new("native-target-warnings");
    dir.write(
        "nux.toml",
        "[app]\ntargets = [\"ios:apple_app_store\"]\n",
    );
    dir.write(
        "main.pr",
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
      column id=\"tip\" popover=\"auto\"
        text \"123\" font-variant-numeric=\"tabular-nums\"
      button press=close
        text \"Close\"
",
    );
    let folder = dir.path.to_str().unwrap();
    let (code, out_native) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "warnings must not fail check:\n{out_native}");
    let parsed: serde_json::Value = serde_json::from_str(&out_native).unwrap();
    let warnings = parsed["warnings"].as_array().expect("warnings array");
    let web_only_ids: Vec<&str> = warnings
        .iter()
        .filter_map(|w| w["id"].as_str())
        .filter(|id| *id == "target.web_only")
        .collect();
    assert_eq!(web_only_ids.len(), 2, "expected 2 target.web_only warnings: {out_native}");

    // Adding web:web silences target.web_only warnings.
    dir.write(
        "nux.toml",
        "[app]\ntargets = [\"ios:apple_app_store\", \"web:web\"]\n",
    );
    let (code, out_mixed) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "{out_mixed}");
    let parsed_mixed: serde_json::Value = serde_json::from_str(&out_mixed).unwrap();
    let mixed_warnings = parsed_mixed["warnings"].as_array().expect("warnings array");
    assert!(
        mixed_warnings.iter().all(|w| w["id"].as_str() != Some("target.web_only")),
        "web:web target must silence target.web_only: {out_mixed}"
    );

    // `nux explain target.web_only --json` includes example targets on both warned & quiet.
    let (explain_code, explain_json) = call(&["explain", "target.web_only", "--json"]);
    assert_eq!(explain_code, CLEAN, "{explain_json}");
    let explained: serde_json::Value = serde_json::from_str(&explain_json).unwrap();
    let answer = &explained["answers"][0];
    assert_eq!(answer["id"].as_str(), Some("target.web_only"), "{explain_json}");
    assert_eq!(answer["warned"]["targets"], serde_json::json!(["ios:apple_app_store"]), "{explain_json}");
    assert_eq!(answer["quiet"]["targets"], serde_json::json!(["ios:apple_app_store"]), "{explain_json}");
}

#[test]
fn check_strict_media_and_build_package_shader_nuxie_media_textures() {
    let png_bytes = |width: u32, height: u32, tag: u8| -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(13u32.to_be_bytes());
        bytes.extend(b"IHDR");
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes.extend([tag; 16]);
        bytes
    };

    let dir = TempDir::new("shader-nuxie-media-build");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "media.pr",
        r#"use picture, Picture from "nuxie/media"

shape FrameSource
  image_urls: string[]

shape Negative
  still: Picture
  depth: Picture

source harbor_negative(): Negative  needs server
  let still = picture(model="fal-ai/nano-banana-pro", prompt="harbor quay")
  let depth = picture(model="fal-ai/nano-banana-pro/edit", prompt="depth map", references=FrameSource(image_urls=[still.address]))
  Negative(still=still, depth=depth)

source mood_tint(mood: enum<"day", "night">): Picture  needs server
  let backdrop = picture(model="xai/grok-imagine-image-2.0", prompt=`${mood == "day" ? "bright day" : "quiet night"}`)
  backdrop
"#,
    );
    dir.write(
        "shaders/viewfinder.wgsl",
        r#"@group(1) @binding(1) var negative: texture_2d<f32>;
@group(1) @binding(2) var depth: texture_2d<f32>;

/// @pass plate scale=0.5
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
  let c = textureSampleLevel(negative, negative_sampler, in.uv, 0.0).rgb;
  let z = textureSampleLevel(depth, depth_sampler, in.uv, 0.0).r;
  let calm = sign(z - 0.5) * smoothstep(0.1, 0.9, abs(z - 0.5));
  return vec4<f32>(c, calm * 0.5 + 0.5);
}

/// @pass develop reads=plate
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
  let soft = textureSampleLevel(plate, plate_sampler, in.uv, 0.0);
  return vec4<f32>(clamp(soft.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#,
    );
    dir.write(
        "shaders/sky.wgsl",
        r#"@group(1) @binding(1) var backdrop: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSample(backdrop, backdrop_sampler, in.uv).rgb, 1.0);
}
"#,
    );
    dir.write(
        "viewfinder.pr",
        r#"use shader from "nux/graphics"

component Viewfinder
  props
    negative: string
    depth: string
    backdrop: string

  view
    column id="stage"
      shader "shaders/viewfinder.wgsl" id="vf" width=320 height=320 negative=negative depth=depth
      shader "shaders/sky.wgsl" id="sky" width=320 height=120 backdrop=backdrop
"#,
    );
    dir.write(
        "main.pr",
        r#"use harbor_negative, mood_tint from "media"
use Viewfinder from "viewfinder"

routes nav
  home "/"

event client opened()

component App
  resource negative = harbor_negative()
  state mood: enum<"day", "night"> = "day"
  resource sky = mood_tint(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Viewfinder(negative=negative.still.address, depth=negative.depth.address, backdrop=sky.address)
"#,
    );
    dir.write(
        "main.test.pr",
        r#"test "opens viewfinder backed by nuxie/media shader textures"
  event opened
  expect route home
  expect has "vf"
  expect state negative.still.address == "media/negative/still"
  expect state negative.depth.address == "media/negative/depth"
  expect state sky.address == "media/sky/day/backdrop"
"#,
    );

    let folder = dir.path.to_str().unwrap();

    // 1. Unresolved: `nux check --json` passes with stand-ins and exposes all 4 media steps,
    //    while `nux check --strict-media --json` fails cleanly listing all missing pictures.
    let (code, check_unresolved) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "stand-in check must pass:\n{check_unresolved}");
    let parsed_unresolved: serde_json::Value = serde_json::from_str(&check_unresolved).unwrap();
    let steps = parsed_unresolved["media_steps"].as_array().expect("media_steps");
    assert_eq!(steps.len(), 4, "expected still, depth, day, night steps: {check_unresolved}");

    let (strict_code, strict_unresolved) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(strict_code, REFUSED, "unresolved shader media must fail --strict-media:\n{strict_unresolved}");
    let parsed_strict: serde_json::Value = serde_json::from_str(&strict_unresolved).unwrap();
    let missing = parsed_strict["missing_media"].as_array().expect("missing_media");
    assert_eq!(missing.len(), 4, "expected 4 missing media steps: {strict_unresolved}");

    // 2. Write verified blobs + `media.lock` for still -> depth + day + night.
    let still_recipe = steps[0]["recipe"].as_str().unwrap().to_owned();
    let day_recipe = steps[2]["recipe"].as_str().unwrap().to_owned();
    let night_recipe = steps[3]["recipe"].as_str().unwrap().to_owned();

    let still_bytes = png_bytes(256, 256, 0x11);
    let depth_bytes = png_bytes(128, 128, 0x22);
    let day_bytes = png_bytes(256, 128, 0x33);
    let night_bytes = png_bytes(256, 128, 0x44);

    let still_hash = nux_bundle_verify::sha256_hex(&still_bytes);
    let depth_hash = nux_bundle_verify::sha256_hex(&depth_bytes);
    let day_hash = nux_bundle_verify::sha256_hex(&day_bytes);
    let night_hash = nux_bundle_verify::sha256_hex(&night_bytes);

    let write_blob = |hash: &str, bytes: &[u8]| {
        let rel = format!(".nuxie/media/{hash}.png");
        let full = dir.path.join(&rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, bytes).unwrap();
        (rel, format!("sha256:{hash}"))
    };
    let (still_rel, still_chosen) = write_blob(&still_hash, &still_bytes);
    let (depth_rel, depth_chosen) = write_blob(&depth_hash, &depth_bytes);
    let (day_rel, day_chosen) = write_blob(&day_hash, &day_bytes);
    let (night_rel, night_chosen) = write_blob(&night_hash, &night_bytes);

    // Resolve step 1 first to obtain step 2's resolved recipe hash.
    dir.write(
        "media.lock",
        &serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": {
                &still_recipe: {
                    "chosen": still_chosen,
                    "made": [still_chosen],
                    "contentType": "image/png"
                }
            }
        })
        .to_string(),
    );
    let (mid_code, mid_out) = call(&["check", folder, "--json"]);
    assert_eq!(mid_code, CLEAN, "{mid_out}");
    let parsed_mid: serde_json::Value = serde_json::from_str(&mid_out).unwrap();
    let depth_recipe = parsed_mid["media_steps"][1]["recipe"].as_str().unwrap().to_owned();

    dir.write(
        "media.lock",
        &serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": {
                &still_recipe: {
                    "chosen": still_chosen,
                    "made": [still_chosen],
                    "contentType": "image/png"
                },
                &depth_recipe: {
                    "chosen": depth_chosen,
                    "made": [depth_chosen],
                    "contentType": "image/png"
                },
                &day_recipe: {
                    "chosen": day_chosen,
                    "made": [day_chosen],
                    "contentType": "image/png"
                },
                &night_recipe: {
                    "chosen": night_chosen,
                    "made": [night_chosen],
                    "contentType": "image/png"
                }
            }
        })
        .to_string(),
    );

    // 3. Resolved: `nux check --strict-media --json` passes with 0 refusals, 0 missing_media,
    //    and all 4 steps resolved with real addresses and dimensions.
    let (ok_code, check_resolved) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(ok_code, CLEAN, "resolved shader media must pass --strict-media:\n{check_resolved}");
    let parsed_ok: serde_json::Value = serde_json::from_str(&check_resolved).unwrap();
    assert_eq!(parsed_ok["missing_media"], serde_json::json!([]));
    let ok_steps = parsed_ok["media_steps"].as_array().unwrap();
    assert_eq!(ok_steps[0]["address"].as_str(), Some(still_rel.as_str()));
    assert_eq!(ok_steps[1]["address"].as_str(), Some(depth_rel.as_str()));
    assert_eq!(ok_steps[2]["address"].as_str(), Some(day_rel.as_str()));
    assert_eq!(ok_steps[3]["address"].as_str(), Some(night_rel.as_str()));

    // 4. `nux build` packages all 4 `.nuxie/media/<sha256>.png` blobs into `manifest.json` + `sha256/*`.
    let out_root = TempDir::new("shader-nuxie-media-out");
    let build_out = out_root.path.join("pub");
    let (build_code, build_stdout) = call(&[
        "build",
        folder,
        build_out.to_str().unwrap(),
        "--experience",
        "shader-media",
        "--json",
    ]);
    assert_eq!(build_code, CLEAN, "nux build failed:\n{build_stdout}");
    let manifest_raw = fs::read_to_string(build_out.join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).unwrap();
    let assets = manifest["assets"].as_array().expect("manifest assets");
    for (rel, hash) in [
        (&still_rel, &still_hash),
        (&depth_rel, &depth_hash),
        (&day_rel, &day_hash),
        (&night_rel, &night_hash),
    ] {
        let entry = assets
            .iter()
            .find(|a| a["path"].as_str() == Some(rel.as_str()))
            .unwrap_or_else(|| panic!("expected `{rel}` in manifest.json: {manifest_raw}"));
        assert_eq!(entry["kind"].as_str(), Some("picture"));
        assert_eq!(entry["sha256"].as_str(), Some(hash.as_str()));
        assert_eq!(entry["key"].as_str(), Some(format!("sha256/{hash}").as_str()));
        assert!(build_out.join(format!("sha256/{hash}")).is_file());
    }
}

#[test]
fn check_strict_media_and_build_package_shader_video_and_poster() {
    let mp4_box = |kind: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        out.extend(u32::try_from(8 + body.len()).unwrap().to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out
    };
    let mut tkhd_body = vec![0u8; 84];
    tkhd_body[40..44].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd_body[56..60].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    tkhd_body[72..76].copy_from_slice(&0x4000_0000u32.to_be_bytes());
    tkhd_body[76..80].copy_from_slice(&(320u32 << 16).to_be_bytes());
    tkhd_body[80..84].copy_from_slice(&(180u32 << 16).to_be_bytes());
    let mut hdlr_body = vec![0u8; 12];
    hdlr_body[8..12].copy_from_slice(b"vide");
    let mut trak_body = mp4_box(b"tkhd", &tkhd_body);
    trak_body.extend(mp4_box(b"mdia", &mp4_box(b"hdlr", &hdlr_body)));
    let mut mp4_bytes = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isom");
    mp4_bytes.extend(mp4_box(b"moov", &mp4_box(b"trak", &trak_body)));
    let video_hash = nux_bundle_verify::sha256_hex(&mp4_bytes);
    let video_rel = format!(".nuxie/media/{video_hash}.mp4");

    let mut jpeg_bytes = vec![0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08];
    jpeg_bytes.extend(180u16.to_be_bytes());
    jpeg_bytes.extend(320u16.to_be_bytes());
    jpeg_bytes.extend([0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF, 0xD9]);
    let poster_hash = nux_bundle_verify::sha256_hex(&jpeg_bytes);
    let poster_rel = format!("{video_rel}.poster.jpg");

    let dir = TempDir::new("shader-video-poster");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "media.pr",
        r#"use video, Video from "nuxie/media"

source promo(): Video  needs server
  let clip = video(model="xai/grok-imagine-video", prompt="ocean mist")
  clip
"#,
    );
    dir.write(
        "shaders/reel.wgsl",
        r#"@group(1) @binding(1) var reel: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSample(reel, reel_sampler, in.uv).rgb, 1.0);
}
"#,
    );
    dir.write(
        "shaders/reel_and_poster.wgsl",
        r#"@group(1) @binding(1) var reel: texture_2d<f32>;
@group(1) @binding(2) var poster: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  let a = textureSample(reel, reel_sampler, in.uv).rgb;
  let b = textureSample(poster, poster_sampler, in.uv).rgb;
  return vec4<f32>(mix(a, b, 0.5), 1.0);
}
"#,
    );

    // 1. Shader binding ONLY `clip.address` (not `clip.poster`): resolving only `.mp4`
    //    must pass `--strict-media` and build `.mp4` cleanly without requiring a poster.
    let main_video_only = r#"use promo from "media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource clip = promo()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Stage(reel=clip.address)

component Stage
  props
    reel: string

  view
    shader "shaders/reel.wgsl" width=320 height=180 reel=reel
"#;
    dir.write("main.pr", main_video_only);
    let folder = dir.path.to_str().unwrap();

    let (init_code, init_out) = call(&["check", folder, "--json"]);
    assert_eq!(init_code, CLEAN, "{init_out}");
    let init_parsed: serde_json::Value = serde_json::from_str(&init_out).unwrap();
    let clip_recipe = init_parsed["media_steps"][0]["recipe"].as_str().unwrap().to_owned();

    let video_full = dir.path.join(&video_rel);
    fs::create_dir_all(video_full.parent().unwrap()).unwrap();
    fs::write(&video_full, &mp4_bytes).unwrap();
    dir.write(
        "media.lock",
        &serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": {
                &clip_recipe: {
                    "chosen": format!("sha256:{video_hash}"),
                    "made": [format!("sha256:{video_hash}")],
                    "contentType": "video/mp4"
                }
            }
        })
        .to_string(),
    );

    let (vid_only_code, vid_only_out) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(
        vid_only_code, CLEAN,
        "shader binding only clip.address must pass --strict-media without a poster:\n{vid_only_out}"
    );

    let out_root = TempDir::new("shader-video-poster-out");
    let build_vid_only = out_root.path.join("vid-only");
    let (build_code, build_out) = call(&[
        "build",
        folder,
        build_vid_only.to_str().unwrap(),
        "--experience",
        "shader-video-only",
        "--json",
    ]);
    assert_eq!(build_code, CLEAN, "nux build video-only failed:\n{build_out}");
    let vid_only_manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(build_vid_only.join("manifest.json")).unwrap()).unwrap();
    assert!(
        vid_only_manifest["assets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["path"].as_str() == Some(video_rel.as_str()) && a["kind"].as_str() == Some("video")),
        "expected `{video_rel}` video in manifest: {vid_only_manifest}"
    );

    // 2. Shader ALSO binding `clip.poster` when `.mp4.poster.jpg` is missing must fail `--strict-media`.
    let main_with_poster = r#"use promo from "media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource clip = promo()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Stage(reel=clip.address, poster=clip.poster)

component Stage
  props
    reel: string
    poster: string

  view
    shader "shaders/reel_and_poster.wgsl" width=320 height=180 reel=reel poster=poster
"#;
    dir.write("main.pr", main_with_poster);

    let (miss_code, miss_out) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(
        miss_code, REFUSED,
        "shader binding clip.poster without local .poster.jpg must fail --strict-media:\n{miss_out}"
    );
    let miss_parsed: serde_json::Value = serde_json::from_str(&miss_out).unwrap();
    let missing = miss_parsed["missing_media"].as_array().expect("missing_media");
    assert_eq!(missing.len(), 1, "{miss_out}");
    assert_eq!(missing[0]["kind"].as_str(), Some("video poster"));

    // 3. Adding valid `.mp4.poster.jpg` makes `--strict-media` pass and `nux build` package both.
    fs::write(dir.path.join(&poster_rel), &jpeg_bytes).unwrap();
    let (ok_code, ok_out) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(
        ok_code, CLEAN,
        "shader binding clip.address + clip.poster must pass --strict-media once poster exists:\n{ok_out}"
    );

    let build_both = out_root.path.join("vid-and-poster");
    let (both_code, both_out) = call(&[
        "build",
        folder,
        build_both.to_str().unwrap(),
        "--experience",
        "shader-video-poster",
        "--json",
    ]);
    assert_eq!(both_code, CLEAN, "nux build video+poster failed:\n{both_out}");
    let both_manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(build_both.join("manifest.json")).unwrap()).unwrap();
    let assets = both_manifest["assets"].as_array().expect("manifest assets");
    let vid_entry = assets
        .iter()
        .find(|a| a["path"].as_str() == Some(video_rel.as_str()))
        .unwrap_or_else(|| panic!("expected `{video_rel}` in manifest: {both_manifest}"));
    assert_eq!(vid_entry["kind"].as_str(), Some("video"));
    assert_eq!(vid_entry["sha256"].as_str(), Some(video_hash.as_str()));
    assert!(build_both.join(format!("sha256/{video_hash}")).is_file());

    let poster_entry = assets
        .iter()
        .find(|a| a["path"].as_str() == Some(poster_rel.as_str()))
        .unwrap_or_else(|| panic!("expected `{poster_rel}` in manifest: {both_manifest}"));
    assert_eq!(poster_entry["kind"].as_str(), Some("picture"));
    assert_eq!(poster_entry["sha256"].as_str(), Some(poster_hash.as_str()));
    assert!(build_both.join(format!("sha256/{poster_hash}")).is_file());
}

#[test]
fn nux_check_drives_snapped_carousel_and_date_wheel_deterministically() {
    let dir = TempDir::new("snapped_scroll_check");
    dir.write(
        "main.pr",
        "\
routes nav
  tour \"/\"

event client opened()

component App
  on opened
    show
  action show
    nav = push(nav, path(\"tour\"))
  view
    for e in stack(nav) key=e.id
      Tour()  presentation=\"cover\"

component Tour
  state page = 0
  state month = 0
  state page_changes = 0
  state month_changes = 0

  action set_page(next: number)
    page = next
    page_changes = page_changes + 1

  action set_month(next: number)
    month = next
    month_changes = month_changes + 1

  action jump_last
    page = 2

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" index=page change=set_page height=220
        row height=\"100%\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 0\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 1\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 2\"
      scroll id=\"monthWheel\" axis=\"y\" snap=\"item\" snap-align=\"center\" index=month change=set_month height=166
        column padding=\"67 0\"
          box height=32
            text \"Jan\"
          box height=32
            text \"Feb\"
          box height=32
            text \"Mar\"
          box height=32
            text \"Apr\"
          box height=32
            text \"May\"
          box height=32
            text \"Jun\"
          box height=32
            text \"Jul\"
          box height=32
            text \"Aug\"
      text `p=${page} m=${month} pc=${page_changes} mc=${month_changes}` id=\"status\"
      button id=\"jump\" press=jump_last
        text \"Jump\"
",
    );
    dir.write(
        "main.test.pr",
        "\
test \"carousel and date wheel drive deterministically\"
  event opened
  expect text \"status\" == \"p=0 m=0 pc=0 mc=0\"
  swipe \"pages\" left
  expect text \"status\" == \"p=1 m=0 pc=1 mc=0\"
  swipe \"pages\" right
  expect text \"status\" == \"p=0 m=0 pc=2 mc=0\"
  tap \"jump\"
  expect text \"status\" == \"p=2 m=0 pc=2 mc=0\"
  swipe \"monthWheel\" up
  expect text \"status\" == \"p=2 m=1 pc=2 mc=1\"
  scroll \"monthWheel\" to 7
  expect text \"status\" == \"p=2 m=7 pc=2 mc=2\"
  swipe \"monthWheel\" down
  expect text \"status\" == \"p=2 m=6 pc=2 mc=3\"
",
    );
    let folder = dir.path.to_str().unwrap();
    let (code, out) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "nux check failed:\n{out}");
    let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
    let tests = parsed["tests"].as_array().expect("tests array");
    assert_eq!(tests.len(), 1);
    assert!(tests[0]["failure"].is_null(), "test failed: {out}");
    assert_eq!(
        tests[0]["needs_screen"].as_array().map(|a| a.len()).unwrap_or(0),
        0,
        "snapped swipe and scroll-to steps must run without needs_screen: {out}"
    );

    // Verify `nux explain` answers every new attribute word cleanly.
    for word in ["snap", "snap-align", "index", "scroll-to", "axis"] {
        let (ec, eout) = call(&["explain", word, "--json"]);
        assert_eq!(ec, CLEAN, "nux explain {word} failed:\n{eout}");
    }
}

#[test]
fn check_strict_media_fails_on_unwired_media_resources_and_passes_when_wired() {
    let png_bytes = |width: u32, height: u32, tag: u8| -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(13u32.to_be_bytes());
        bytes.extend(b"IHDR");
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes.extend([tag; 16]);
        bytes
    };

    let dir = TempDir::new("unused-media-strict");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "media.pr",
        r#"use picture, Picture from "nuxie/media"

shape Roll
  frame_a: Picture
  frame_b: Picture

source develop_roll(): Roll  needs server
  let frame_a = picture(model="nano-banana-2", prompt="35mm sunlit beach")
  let frame_b = picture(model="nano-banana-2", prompt="35mm neon arcade")
  Roll(frame_a=frame_a, frame_b=frame_b)
"#,
    );
    // Start with `roll` declared and resolved in `media.lock`, yet NEVER wired into UI.
    dir.write(
        "main.pr",
        r#"use develop_roll from "media"

routes nav
  home "/"

event client opened()

component App
  resource roll = develop_roll()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column id="home"
      text "No media wired yet"
"#,
    );
    dir.write(
        "main.test.pr",
        r#"test "opens home"
  event opened
  expect route home
"#,
    );

    let folder = dir.path.to_str().unwrap();

    // Resolve both steps in `media.lock` so `missing_media` is empty!
    let (code0, out0) = call(&["check", folder, "--json"]);
    assert_eq!(code0, CLEAN, "initial plain check should pass with warnings:\n{out0}");
    let initial: serde_json::Value = serde_json::from_str(&out0).unwrap();
    let steps = initial["media_steps"].as_array().expect("media_steps");
    assert_eq!(steps.len(), 2, "expected 2 media steps: {out0}");

    let mut entries = serde_json::Map::new();
    for (idx, step) in steps.iter().enumerate() {
        let recipe = step["recipe"].as_str().unwrap();
        let bytes = png_bytes(128, 128, (idx as u8) + 1);
        let hash = nux_bundle_verify::sha256_hex(&bytes);
        let rel = format!(".nuxie/media/{hash}.png");
        let full = dir.path.join(&rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, &bytes).unwrap();
        let chosen = format!("sha256:{hash}");
        entries.insert(
            recipe.to_owned(),
            serde_json::json!({
                "chosen": chosen,
                "made": [chosen],
                "contentType": "image/png",
            }),
        );
    }
    dir.write(
        "media.lock",
        &serde_json::to_string_pretty(&serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": entries,
        }))
        .unwrap(),
    );

    // 1. Plain `nux check --json` passes (exit 0) but emits `media.unused_resource`
    //    warnings AND populates `unused_media_resources` with both steps.
    let (plain_code, plain_json) = call(&["check", folder, "--json"]);
    assert_eq!(plain_code, CLEAN, "plain check should exit 0 with warnings:\n{plain_json}");
    let plain: serde_json::Value = serde_json::from_str(&plain_json).unwrap();
    let plain_warnings = plain["warnings"].as_array().expect("warnings");
    assert_eq!(
        plain_warnings.iter().filter(|w| w["id"] == "media.unused_resource").count(),
        2,
        "expected 2 media.unused_resource warnings: {plain_json}"
    );
    let unused_plain = plain["unused_media_resources"].as_array().expect("unused_media_resources");
    assert_eq!(unused_plain.len(), 2, "expected 2 unused_media_resources: {plain_json}");
    assert_eq!(unused_plain[0]["file"], "media.pr");
    assert_eq!(unused_plain[0]["resource"], "roll");

    // 2. `nux check --strict-media --json` MUST FAIL (exit 1) even though `missing_media` is empty!
    let (strict_code, strict_json) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(strict_code, REFUSED, "unwired resolved media must fail --strict-media:\n{strict_json}");
    let strict: serde_json::Value = serde_json::from_str(&strict_json).unwrap();
    assert_eq!(strict["missing_media"].as_array().unwrap().len(), 0, "all blobs resolved: {strict_json}");
    assert_eq!(strict["unused_media_resources"].as_array().unwrap().len(), 2, "both unused: {strict_json}");

    let (strict_text_code, strict_text) = call(&["check", folder, "--strict-media"]);
    assert_eq!(strict_text_code, REFUSED, "text --strict-media must fail:\n{strict_text}");
    assert!(strict_text.contains("unused media:"), "expected `unused media:` summary in text output:\n{strict_text}");

    // 3. Wire both media pictures into `Home` -> 0 warnings and `--strict-media` PASSES (exit 0)!
    dir.write(
        "main.pr",
        r#"use develop_roll, Roll from "media"

routes nav
  home "/"

event client opened()

component App
  resource roll = develop_roll()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(roll=roll)

component Home
  props
    roll: Roll

  view
    column id="home"
      image roll.frame_a.address width=128 height=128
      image roll.frame_b.address width=128 height=128
"#,
    );
    let (wired_code, wired_json) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(wired_code, CLEAN, "wired resolved media must pass --strict-media:\n{wired_json}");
    let wired: serde_json::Value = serde_json::from_str(&wired_json).unwrap();
    assert_eq!(wired["warnings"].as_array().unwrap().len(), 0, "expected 0 warnings: {wired_json}");
    assert_eq!(wired["missing_media"].as_array().unwrap().len(), 0, "{wired_json}");
    assert_eq!(wired["unused_media_resources"].as_array().unwrap().len(), 0, "{wired_json}");

    // 4. Uncapped reporting past MAX_WARNINGS (20): 24 unwired media steps
    //    (matching Wave 1 `dispo`) cap `warnings` at 20 with `more_warnings == 4`,
    //    while `unused_media_resources` exposes all 24 and `--strict-media` fails.
    let mut fields = String::new();
    let mut lets = String::new();
    let mut args = String::new();
    for i in 0..24 {
        fields.push_str(&format!("  f{i}: Picture\n"));
        lets.push_str(&format!("  let f{i} = picture(model=\"nano-banana-2\", prompt=\"frame {i}\")\n"));
        if i > 0 {
            args.push_str(", ");
        }
        args.push_str(&format!("f{i}=f{i}"));
    }
    let dir24 = TempDir::new("unused-media-24");
    dir24.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir24.write(
        "media.pr",
        &format!(
            "use picture, Picture from \"nuxie/media\"\n\nshape BigRoll\n{fields}\nsource develop_big(): BigRoll  needs server\n{lets}  BigRoll({args})\n"
        ),
    );
    dir24.write(
        "main.pr",
        r#"use develop_big from "media"

routes nav
  home "/"

event client opened()

component App
  resource roll = develop_big()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    text "Unwired"
"#,
    );
    let folder24 = dir24.path.to_str().unwrap();
    let (c24_init, out24_init) = call(&["check", folder24, "--json"]);
    assert_eq!(c24_init, CLEAN, "{out24_init}");
    let v24_init: serde_json::Value = serde_json::from_str(&out24_init).unwrap();
    let steps24 = v24_init["media_steps"].as_array().unwrap();
    assert_eq!(steps24.len(), 24);
    let mut entries24 = serde_json::Map::new();
    for (idx, step) in steps24.iter().enumerate() {
        let recipe = step["recipe"].as_str().unwrap();
        let bytes = png_bytes(64, 64, (idx as u8) + 10);
        let hash = nux_bundle_verify::sha256_hex(&bytes);
        let rel = format!(".nuxie/media/{hash}.png");
        let full = dir24.path.join(&rel);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, &bytes).unwrap();
        let chosen = format!("sha256:{hash}");
        entries24.insert(
            recipe.to_owned(),
            serde_json::json!({
                "chosen": chosen,
                "made": [chosen],
                "contentType": "image/png",
            }),
        );
    }
    dir24.write(
        "media.lock",
        &serde_json::to_string_pretty(&serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": entries24,
        }))
        .unwrap(),
    );
    let (c24_strict, out24_strict) = call(&["check", folder24, "--strict-media", "--json"]);
    assert_eq!(c24_strict, REFUSED, "24 unwired resolved blobs must fail --strict-media:\n{out24_strict}");
    let v24_strict: serde_json::Value = serde_json::from_str(&out24_strict).unwrap();
    assert_eq!(v24_strict["missing_media"].as_array().unwrap().len(), 0);
    assert_eq!(v24_strict["unused_media_resources"].as_array().unwrap().len(), 24);
    assert_eq!(v24_strict["warnings"].as_array().unwrap().len(), 20);
    assert_eq!(v24_strict["more_warnings"].as_u64(), Some(4));

    // 5. `nux explain media.unused_resource` works in both text and JSON.
    let (et_code, et_out) = call(&["explain", "media.unused_resource"]);
    assert_eq!(et_code, CLEAN, "nux explain media.unused_resource text failed:\n{et_out}");
    assert!(et_out.contains("media.unused_resource"));
    let (ej_code, ej_out) = call(&["explain", "media.unused_resource", "--json"]);
    assert_eq!(ej_code, CLEAN, "nux explain media.unused_resource --json failed:\n{ej_out}");
    let ej: serde_json::Value = serde_json::from_str(&ej_out).unwrap();
    assert_eq!(ej["answers"][0]["kind"], "warning");
    assert_eq!(ej["answers"][0]["id"], "media.unused_resource");
}

#[test]
fn check_unused_component_warning_and_live_vs_dead_svg_metrics() {
    let dir = TempDir::new("unused-component-svg");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "widgets.pr",
        r#"export component ExportedCard
  view
    text "Public component"

component LeftoverSvgFallback
  view
    svg width=100 height=100 viewBox="0 0 100 100"
      path d="M10 10 L90 90 M90 10 L10 90" stroke=#ff5500 stroke-width=4 fill="none"
"#,
    );
    dir.write(
        "main.pr",
        r#"use ExportedCard from "widgets"

routes nav
  home "/"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column id="home"
      MountedCalligraphy()

component MountedCalligraphy
  view
    svg width=300 height=120 viewBox="0 0 300 120"
      path d="M12 90 C60 12, 120 12, 180 90 S260 110, 290 40" stroke=#f0e6d2 stroke-width=3 fill="none"
"#,
    );
    dir.write(
        "main.test.pr",
        r#"test "mounts calligraphy"
  event opened
  expect route home
"#,
    );

    let folder = dir.path.to_str().unwrap();
    let (code, out) = call(&["check", folder, "--json"]);
    assert_eq!(code, CLEAN, "unused.component is a warning, not a refusal:\n{out}");
    let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();

    let warnings = parsed["warnings"].as_array().expect("warnings");
    let uc_warnings: Vec<_> = warnings.iter().filter(|w| w["id"] == "unused.component").collect();
    assert_eq!(uc_warnings.len(), 1, "only LeftoverSvgFallback should warn (NOT MountedCalligraphy or ExportedCard): {out}");
    assert_eq!(uc_warnings[0]["file"], "widgets");

    let unused_components = parsed["unused_components"].as_array().expect("unused_components");
    assert_eq!(unused_components.len(), 1, "{out}");
    assert_eq!(unused_components[0]["name"], "LeftoverSvgFallback");
    assert_eq!(unused_components[0]["file"], "widgets.pr");
    assert_eq!(unused_components[0]["svg_count"], 1);
    let dead_svg_bytes = unused_components[0]["svg_bytes"].as_u64().unwrap();
    assert!(dead_svg_bytes > 50, "{out}");

    let svg_metrics = &parsed["svg_metrics"];
    assert_eq!(svg_metrics["live_count"], 1, "{out}");
    assert!(svg_metrics["live_bytes"].as_u64().unwrap() > 80, "{out}");
    assert_eq!(svg_metrics["dead_count"], 1, "{out}");
    assert_eq!(svg_metrics["dead_bytes"], dead_svg_bytes, "{out}");

    // Verify `nux explain unused.component` works in text & JSON.
    let (et_code, et_out) = call(&["explain", "unused.component"]);
    assert_eq!(et_code, CLEAN, "nux explain unused.component failed:\n{et_out}");
    assert!(et_out.contains("unused.component"));
    let (ej_code, ej_out) = call(&["explain", "unused.component", "--json"]);
    assert_eq!(ej_code, CLEAN, "nux explain unused.component --json failed:\n{ej_out}");
    let ej: serde_json::Value = serde_json::from_str(&ej_out).unwrap();
    assert_eq!(ej["answers"][0]["kind"], "warning");
    assert_eq!(ej["answers"][0]["id"], "unused.component");
}

#[test]
fn check_strict_media_shader_duplicate_blob_keeps_standin_and_resolved_parity() {
    let png_bytes = |width: u32, height: u32, tag: u8| -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend(13u32.to_be_bytes());
        bytes.extend(b"IHDR");
        bytes.extend(width.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes.extend([tag; 16]);
        bytes
    };

    let dir = TempDir::new("shader-dup-blob-unused");
    dir.write("nux.toml", "[app]\nplatform = \"nuxie\"\n");
    dir.write(
        "shaders/quad.wgsl",
        r#"@group(1) @binding(1) var tex: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  return vec4<f32>(textureSample(tex, tex_sampler, in.uv).rgb, 1.0);
}
"#,
    );
    dir.write(
        "main.pr",
        r#"use picture from "nuxie/media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource used_tex = picture(model="nano-banana-2", prompt="active shader texture")
  resource unused_dup = picture(model="nano-banana-2", prompt="unused shader texture sharing same blob")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(tex=used_tex.address)

component Home
  props
    tex: string

  view
    column id="home"
      shader "shaders/quad.wgsl" id="quad" width=240 height=240 tex=tex
"#,
    );
    let folder = dir.path.to_str().unwrap();

    // 1. Before `media.lock` (stand-in mode): `used_tex` is used, `unused_dup` is unused.
    let (standin_code, standin_json) = call(&["check", folder, "--json"]);
    assert_eq!(standin_code, CLEAN, "stand-in check must pass:\n{standin_json}");
    let standin: serde_json::Value = serde_json::from_str(&standin_json).unwrap();
    let standin_unused = standin["unused_media_resources"].as_array().expect("unused_media_resources");
    assert_eq!(standin_unused.len(), 1, "stand-in should report only unused_dup: {standin_json}");
    assert_eq!(standin_unused[0]["resource"], "unused_dup");

    // 2. Resolve BOTH steps in `media.lock` to the EXACT SAME content-addressed PNG blob!
    let shared_bytes = png_bytes(128, 128, 0x77);
    let shared_hash = nux_bundle_verify::sha256_hex(&shared_bytes);
    let rel = format!(".nuxie/media/{shared_hash}.png");
    let full = dir.path.join(&rel);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(&full, &shared_bytes).unwrap();
    let chosen = format!("sha256:{shared_hash}");

    let steps = standin["media_steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    let mut entries = serde_json::Map::new();
    for step in steps {
        let recipe = step["recipe"].as_str().unwrap();
        entries.insert(
            recipe.to_owned(),
            serde_json::json!({
                "chosen": chosen,
                "made": [chosen],
                "contentType": "image/png",
            }),
        );
    }
    dir.write(
        "media.lock",
        &serde_json::to_string_pretty(&serde_json::json!({
            "schema": "nuxie.media-lock.v1",
            "entries": entries,
        }))
        .unwrap(),
    );

    // 3. Resolved `--strict-media --json`: MUST STILL detect `unused_dup` as unused
    //    and fail exit 1 (zero false-pass from matching shared blob `.address`!).
    let (strict_code, strict_json) = call(&["check", folder, "--strict-media", "--json"]);
    assert_eq!(
        strict_code, REFUSED,
        "resolved duplicate-blob unused shader media must still fail --strict-media:\n{strict_json}"
    );
    let strict: serde_json::Value = serde_json::from_str(&strict_json).unwrap();
    assert_eq!(strict["missing_media"].as_array().unwrap().len(), 0, "{strict_json}");
    let resolved_unused = strict["unused_media_resources"].as_array().expect("unused_media_resources");
    assert_eq!(resolved_unused.len(), 1, "resolved parity must still flag unused_dup: {strict_json}");
    assert_eq!(resolved_unused[0]["resource"], "unused_dup");
}

#[test]
fn nux_check_enforces_nuxie_records_and_function_target_capabilities_and_standalone_refusal() {
    let dir = TempDir::new("records-and-functions");
    dir.write(
        "main.pr",
        r#"use customerRecord, publicRecords from "nuxie/records"

shape Wrapped2026
  total_workouts: number

shape CampaignCard
  headline: string

shape SendAck
  ok: boolean

send sendMessage(thread_id: string, body: string): SendAck  needs server, functions.support.send_message

routes nav
  home "/"

event client started()

component App
  resource wrapped: option<Wrapped2026> = customerRecord("wrapped_2026", "2026")
  resource campaigns: CampaignCard[] = publicRecords("campaigns")
  mutation sent: SendAck

  on started
    open

  action open
    nav = push(nav, path("home"))

  action submit
    send sent = sendMessage(thread_id="t1", body="hello")

  view
    for e in stack(nav) key=e.id
      Home(wrapped=wrapped, count=length(campaigns), submit=submit)

component Home
  props
    wrapped: option<Wrapped2026>
    count: number
    submit: action

  derive workouts_label = match wrapped { case some(w) => `${w.total_workouts}`, case none => "0" }

  view
    column
      text workouts_label id="workouts"
      text `${count}` id="count"
      button id="send" press=submit
        text "Send"
"#,
    );
    dir.write(
        "main.test.pr",
        r#"test "records and function target run cleanly"
  provide ui, server, records.customer.wrapped_2026, records.public.campaigns, functions.support.send_message
  given wrapped = some(Wrapped2026(total_workouts=19))
  given campaigns = [CampaignCard(headline="Winter")]
  event started
  expect text "workouts" == "19"
  expect text "count" == "1"
  tap "send"
  expect called sendMessage thread_id="t1" body="hello"
  sendMessage answers ok=true
"#,
    );
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "records.customer.wrapped_2026",
  "records.public.campaigns",
  "functions.support.send_message",
]
"#,
    );
    let dir_s = dir.path.to_str().unwrap();

    // 1. Complete `[capabilities].required` passes `nux check` and `.test.pr`.
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(code, CLEAN, "expected clean nux check:\n{out}");

    // 2. Omitting `records.customer.wrapped_2026` refuses with `capability.undeclared`.
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "records.public.campaigns",
  "functions.support.send_message",
]
"#,
    );
    let (code, out) = call(&["check", dir_s, "--json"]);
    assert_eq!(code, REFUSED, "missing records capability must refuse:\n{out}");
    assert!(
        out.contains("capability.undeclared") && out.contains("records.customer.wrapped_2026"),
        "{out}"
    );

    // 3. Omitting `functions.support.send_message` refuses with `capability.undeclared`.
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "records.customer.wrapped_2026",
  "records.public.campaigns",
]
"#,
    );
    let (code, out) = call(&["check", dir_s, "--json"]);
    assert_eq!(code, REFUSED, "missing function capability must refuse:\n{out}");
    assert!(
        out.contains("capability.undeclared") && out.contains("functions.support.send_message"),
        "{out}"
    );

    // 4. `--standalone` refuses `"nuxie/records"` and cloud function externs.
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "records.customer.wrapped_2026",
  "records.public.campaigns",
  "functions.support.send_message",
]
"#,
    );
    let (code, out) = call(&["check", dir_s, "--standalone", "--json"]);
    assert_eq!(code, REFUSED, "--standalone must refuse cloud records & functions:\n{out}");
    assert!(out.contains("standalone.platform_library"), "{out}");

    // 5. `nux explain` documents both `records.shape` and `nuxie/records`.
    let (explain_shape_code, explain_shape_out) = call(&["explain", "records.shape"]);
    assert_eq!(explain_shape_code, CLEAN, "{explain_shape_out}");
    assert!(explain_shape_out.contains("records.shape"), "{explain_shape_out}");
    let (explain_lib_code, explain_lib_out) = call(&["explain", "nuxie/records"]);
    assert_eq!(explain_lib_code, CLEAN, "{explain_lib_out}");
    assert!(explain_lib_out.contains("customerRecord"), "{explain_lib_out}");
}

#[test]
fn nux_check_enforces_nuxie_realtime_capabilities_and_standalone_refusal() {
    let dir = TempDir::new("nuxie-realtime");
    dir.write(
        "main.pr",
        r#"use watchTopic from "nuxie/realtime"

shape ChatMessage
  id: string
  body: string

shape ThreadMessages
  messages: ChatMessage[]

source listMessages(thread_id: string, tick: number): ThreadMessages  needs server, functions.support.list_messages

routes nav
  chat "/"

event client started()

component App
  state thread_id = "t1"
  resource live_tick = watchTopic("support", "inbox")
  resource messages = listMessages(thread_id=thread_id, tick=live_tick)

  on started
    open

  action open
    nav = push(nav, path("chat"))

  view
    for e in stack(nav) key=e.id
      Chat(tick=live_tick, count=length(messages.messages))

component Chat
  props
    tick: number
    count: number

  view
    column
      text `rev ${tick}` id="tick"
      text `${count} messages` id="count"
"#,
    );
    dir.write(
        "main.test.pr",
        r#"test "nuxie/realtime runs cleanly with given and answers"
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  given live_tick = 1
  given messages = ThreadMessages(messages=[ChatMessage(id="m1", body="Hello")])
  event started
  expect text "tick" == "rev 1"
  expect text "count" == "1 messages"

test "watchTopic answers triggers dependent refetch"
  provide ui, server, realtime.support.inbox, functions.support.list_messages
  event started
  expect called watchTopic tool="support" topic="inbox"
  expect called listMessages thread_id="t1" tick=0
  listMessages answers messages=[ChatMessage(id="m1", body="Initial")]
  expect text "count" == "1 messages"
  watchTopic answers 2
  expect text "tick" == "rev 2"
  expect called listMessages thread_id="t1" tick=2
  listMessages answers messages=[ChatMessage(id="m1", body="Hi"), ChatMessage(id="m2", body="New")]
  expect text "count" == "2 messages"
"#,
    );
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "realtime.support.inbox",
  "functions.support.list_messages",
]
"#,
    );
    let dir_s = dir.path.to_str().unwrap();

    // 1. Complete `[capabilities].required` passes `nux check` and `.test.pr`.
    let (code, out) = call(&["check", dir_s]);
    assert_eq!(code, CLEAN, "expected clean nux check:\n{out}");

    // 2. Omitting `realtime.support.inbox` refuses with `capability.undeclared`.
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "functions.support.list_messages",
]
"#,
    );
    let (code, out) = call(&["check", dir_s, "--json"]);
    assert_eq!(code, REFUSED, "missing realtime capability must refuse:\n{out}");
    assert!(
        out.contains("capability.undeclared") && out.contains("realtime.support.inbox"),
        "{out}"
    );

    // 3. `--standalone` refuses `"nuxie/realtime"`.
    dir.write(
        "nux.toml",
        r#"[app]
platform = "nuxie"

[capabilities]
required = [
  "realtime.support.inbox",
  "functions.support.list_messages",
]
"#,
    );
    let (code, out) = call(&["check", dir_s, "--standalone", "--json"]);
    assert_eq!(code, REFUSED, "--standalone must refuse nuxie/realtime:\n{out}");
    assert!(out.contains("standalone.platform_library"), "{out}");

    // 4. `nux explain nuxie/realtime` documents `watchTopic` and its `needs` clause.
    let (explain_code, explain_out) = call(&["explain", "nuxie/realtime"]);
    assert_eq!(explain_code, CLEAN, "{explain_out}");
    assert!(
        explain_out.contains("watchTopic") && explain_out.contains("realtime.<tool>.<topic>"),
        "{explain_out}"
    );

    // 5. Dynamic `topic` refuses with `capability.dynamic_argument`.
    dir.write(
        "main.pr",
        r#"use watchTopic from "nuxie/realtime"

component App
  state topic_name = "inbox"
  resource live_tick = watchTopic("support", topic_name)
"#,
    );
    dir.write("main.test.pr", "");
    let (dyn_code, dyn_out) = call(&["check", dir_s, "--json"]);
    assert_eq!(dyn_code, REFUSED, "dynamic topic must refuse:\n{dyn_out}");
    assert!(dyn_out.contains("capability.dynamic_argument"), "{dyn_out}");
}
