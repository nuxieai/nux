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

resource current_account: Account  needs client
source lookup_tier(id: string): string  needs client
send sync_badge(count: number)  needs client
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
        "[app]\nplatform = \"standalone\"\nbundle_id = \"com.acme.ext\"\n\n[dependencies]\n\"acme\" = \"./libs/acme\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("nux.toml"),
        "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n",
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
    assert_eq!(manifest["packageLock"][0]["name"], "acme");
    assert_eq!(manifest["packageLock"][0]["version"], "1.0.0");
    assert_eq!(manifest["packageLock"][0]["sha256"].as_str().map(str::len), Some(64));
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
    fs::write(exp.join("nux.toml"), "[dependencies]\n\"acme\" = \"./acme\"\n").unwrap();
    fs::write(lib_dir.join("nux.toml"), "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n").unwrap();
    fs::write(lib_dir.join("account.pr"), ACME_ACCOUNT).unwrap();

    let (code, out) = call(&["check", exp.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "vendored `./acme` library dir must compile cleanly:\n{out}");

    // Overriding a vendored `./acme` prefix via `--lib acme=<other>` must keep
    // the original `./acme` directory excluded from local scanning so it does
    // not trip `file.library_path`.
    let alt_lib = tmp.path.join("alt_acme");
    fs::create_dir_all(&alt_lib).unwrap();
    fs::write(alt_lib.join("nux.toml"), "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n").unwrap();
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
    fs::write(exp.join("nux.toml"), "[dependencies]\n\"acme\" = \"./libs/old\"\n").unwrap();
    fs::write(old_lib.join("nux.toml"), "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n").unwrap();
    // `old_lib` lacks `account.pr`, while `--lib acme=<new_lib>` supplies it.
    fs::write(new_lib.join("nux.toml"), "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n").unwrap();
    fs::write(new_lib.join("account.pr"), ACME_ACCOUNT).unwrap();

    let (fail_code, _) = call(&["check", exp.to_str().unwrap()]);
    assert_eq!(fail_code, REFUSED);

    let lib_flag = format!("acme={}", new_lib.display());
    let (ok_code, ok_out) = call(&["check", exp.to_str().unwrap(), "--lib", &lib_flag]);
    assert_eq!(ok_code, CLEAN, "--lib override should succeed:\n{ok_out}");

    // Reserved package names, >2-segment names, and missing `=` exit with code 2 (`WRONG`).
    for bad in ["nux=./x", "nuxie=./x", "nux/store=./x", "a/b/c=./x", "missing_equals"] {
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
    fs::write(bad_lib.join("nux.toml"), "[lib]\nname = \"acme\"\nversion = \"1.0.0\"\n").unwrap();
    fs::write(bad_lib.join("account.pr"), "send sync_badge(count: number)  needs server\n").unwrap();
    let bad_flag = format!("acme={}", bad_lib.display());
    let (refused_code, refused_out) = call(&["check", exp.to_str().unwrap(), "--lib", &bad_flag]);
    assert_eq!(refused_code, REFUSED);
    assert!(
        refused_out.contains("library.declaration") && refused_out.contains("send sync_badge(count: number)  needs server"),
        "expected refusal with external library source line:\n{refused_out}"
    );
}

#[test]
fn transitive_packages_exports_aliases_host_contracts_and_package_lock_work_end_to_end() {
    let tmp = TempDir::new("pkg-graph-e2e");
    let math_dir = tmp.path.join("packages/math");
    let ui_dir = tmp.path.join("packages/ui");
    let app_dir = tmp.path.join("app");
    let out_dir = tmp.path.join("dist.nux");
    fs::create_dir_all(&math_dir).unwrap();
    fs::create_dir_all(&ui_dir).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    fs::write(
        math_dir.join("nux.toml"),
        "[lib]\nname = \"acme/math\"\nversion = \"1.2.0\"\n",
    )
    .unwrap();
    fs::write(
        math_dir.join("main.pr"),
        "export fn double(n: number): number = n * 2\nfn secret(n: number): number = n + 99\n",
    )
    .unwrap();

    fs::write(
        ui_dir.join("nux.toml"),
        "[lib]\nname = \"workspace/ui\"\nversion = \"1.0.0\"\nhost = \"nuxie/workspace@1\"\n\
         [dependencies]\n\"acme/math\" = { path = \"../math\", version = \"^1.0.0\" }\n\
         [exports]\n\".\" = \"main.pr\"\n",
    )
    .unwrap();
    fs::write(
        ui_dir.join("internal.pr"),
        "export fn pad_count(n: number): number = n + 1\n",
    )
    .unwrap();
    fs::write(
        ui_dir.join("main.pr"),
        "use pad_count from \"./internal\"\n\
         export use double from \"acme/math\"\n\
         export fn padded_double(n: number): number = double(pad_count(n))\n",
    )
    .unwrap();

    fs::write(
        app_dir.join("nux.toml"),
        "[app]\nname = \"review-tool\"\nversion = \"1.0.0\"\nbundle_version = 3\n\
         host = \"nuxie/workspace@1\"\ncatalog = \"sandboxed\"\nbudget = \"workspace-tool\"\n\
         [capabilities]\nrequired = []\n\
         [dependencies]\n\"workspace/ui\" = { path = \"../packages/ui\", version = \"^1.0.0\" }\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("main.pr"),
        concat!(
            "use double as scale2, padded_double from \"workspace/ui\"\n",
            "event client opened()\n",
            "component App\n",
            "  derive a = scale2(3)\n",
            "  derive b = padded_double(3)\n",
            "  on opened\n",
            "    done\n",
            "  action done\n",
            "    exit\n",
        ),
    )
    .unwrap();

    let (code, out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(code, CLEAN, "transitive package check failed:\n{out}");

    let (build_code, build_out) = call(&[
        "build",
        app_dir.to_str().unwrap(),
        out_dir.to_str().unwrap(),
        "--created-at",
        "2026-12-22T00:00:00Z",
    ]);
    assert_eq!(build_code, CLEAN, "transitive package build failed:\n{build_out}");

    let manifest_bytes = fs::read(out_dir.join("manifest.json")).unwrap();
    let parsed = nux_bundle_verify::parse_manifest(&manifest_bytes).expect("parse manifest");
    assert_eq!(parsed.host.as_deref(), Some("nuxie/workspace@1"));
    assert_eq!(parsed.version, Some(3));
    assert_eq!(parsed.package_lock.len(), 2);
    assert_eq!(parsed.package_lock[0].name, "acme/math");
    assert_eq!(parsed.package_lock[0].version, "1.2.0");
    assert_eq!(parsed.package_lock[0].host, None);
    assert_eq!(parsed.package_lock[1].name, "workspace/ui");
    assert_eq!(parsed.package_lock[1].host.as_deref(), Some("nuxie/workspace@1"));
    assert_eq!(parsed.package_lock[1].dependencies, vec!["acme/math"]);

    // VerifyPolicy::expected_host enforces host contract fail-closed.
    let ok_policy = nux_bundle_verify::VerifyPolicy {
        expected_host: Some("nuxie/workspace@1".to_owned()),
        ..Default::default()
    };
    assert!(nux_bundle_verify::enforce_policy(&parsed, &ok_policy).is_ok());
    let wrong_host_policy = nux_bundle_verify::VerifyPolicy {
        expected_host: Some("nux/device@1".to_owned()),
        ..Default::default()
    };
    assert!(nux_bundle_verify::enforce_policy(&parsed, &wrong_host_policy).is_err());

    // Importing a private module (`workspace/ui/internal`) or non-direct transitive dep (`acme/math`) from the app is refused.
    fs::write(
        app_dir.join("main.pr"),
        "use pad_count from \"workspace/ui/internal\"\ncomponent App\n",
    )
    .unwrap();
    let (priv_code, priv_out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(priv_code, REFUSED);
    assert!(priv_out.contains("private module"), "{priv_out}");

    fs::write(
        app_dir.join("main.pr"),
        "use double from \"acme/math\"\ncomponent App\n",
    )
    .unwrap();
    let (phantom_code, phantom_out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(phantom_code, REFUSED);
    assert!(phantom_out.contains("not a direct dependency"), "{phantom_out}");
}

#[test]
fn typed_host_widgets_build_web_dom_without_host_features_and_emit_required_widgets_manifest() {
    let tmp = TempDir::new("typed_host_widgets_e2e");
    let dir = &tmp.path;
    let ui_dir = dir.join("packages/workspace-ui");
    let app_dir = dir.join("app");
    let out_dir = dir.join("dist");
    fs::create_dir_all(&ui_dir).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    fs::write(
        ui_dir.join("nux.toml"),
        "[lib]\nname = \"workspace/ui\"\nversion = \"1.0.0\"\nhost = \"nuxie/workspace@1\"\n",
    )
    .unwrap();
    fs::write(
        ui_dir.join("main.pr"),
        "\
shape GridColumn
  key: string
  label: string

shape GridRow
  id: string
  cells: string[]

tag ui-data-grid host=\"workspace-ui\"
  columns: GridColumn[]
  rows: GridRow[]
  selected_id: option<string>
  sort_dir: enum<\"asc\", \"desc\">
  loading: boolean
  has_more: boolean
  event on_select(id: string)
  event on_sort(key: string, dir: string)
  event on_load_more()

tag ui-chart host=\"workspace-ui\"
  kind: enum<\"line\", \"bar\", \"area\">
  empty_label: string

tag ui-unused-preview host=\"workspace-ui\"
  label: string
",
    )
    .unwrap();

    fs::write(
        app_dir.join("nux.toml"),
        "\
[app]
name = \"experiments-dashboard\"
version = \"0.1.0\"
catalog = \"standalone\"
host = \"nuxie/workspace@1\"
budget = \"workspace-tool\"

[dependencies]
\"workspace/ui\" = { path = \"../packages/workspace-ui\" }
",
    )
    .unwrap();
    fs::write(
        app_dir.join("main.pr"),
        "\
use GridColumn, GridRow, ui-data-grid, ui-chart, ui-unused-preview from \"workspace/ui\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Screen

component Screen
  state cols: GridColumn[] = [GridColumn(key = \"name\", label = \"Name\")]
  state rows: GridRow[] = [GridRow(id = \"exp_1\", cells = [\"Paywall Test\"])]
  state selected: option<string> = none
  state sort_dir: enum<\"asc\", \"desc\"> = \"asc\"
  action on_pick(id: string)
    selected = some(id)
  action on_resort(key: string, dir: string)
    if dir == \"desc\"
      sort_dir = \"desc\"
    else
      sort_dir = \"asc\"
  action on_more
    selected = none
  view
    column flex=1
      ui-data-grid flex=1 columns=cols rows=rows selected_id=selected sort_dir=sort_dir loading=false has_more=false on_select=on_pick on_sort=on_resort on_load_more=on_more
      ui-chart height=220 kind=\"line\" empty_label=\"No metrics\"

component UnusedPreview
  view
    ui-unused-preview label=\"unreachable\"
",
    )
    .unwrap();

    let (check_code, check_out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(check_code, CLEAN, "workspace widget tool check failed:\n{check_out}");

    let (build_code, build_out) = call(&[
        "build",
        app_dir.to_str().unwrap(),
        out_dir.to_str().unwrap(),
        "--web-dom",
        "--created-at",
        "2026-12-22T00:00:00Z",
    ]);
    assert_eq!(build_code, CLEAN, "workspace widget tool --web-dom build failed:\n{build_out}");

    let manifest_bytes = fs::read(out_dir.join("manifest.json")).unwrap();
    let parsed = nux_bundle_verify::parse_manifest(&manifest_bytes).expect("parse manifest");
    assert_eq!(parsed.host.as_deref(), Some("nuxie/workspace@1"));
    assert_eq!(parsed.required_widgets, vec!["ui-chart", "ui-data-grid"]);

    // Verify `allowed_widgets` policy enforcement.
    assert!(nux_bundle_verify::enforce_policy(
        &parsed,
        &nux_bundle_verify::VerifyPolicy {
            expected_host: Some("nuxie/workspace@1".to_owned()),
            allowed_widgets: Some(vec!["ui-chart".to_owned(), "ui-data-grid".to_owned()]),
            ..Default::default()
        }
    )
    .is_ok());
    assert!(nux_bundle_verify::enforce_policy(
        &parsed,
        &nux_bundle_verify::VerifyPolicy {
            expected_host: Some("nuxie/workspace@1".to_owned()),
            allowed_widgets: Some(vec!["ui-data-grid".to_owned()]),
            ..Default::default()
        }
    )
    .is_err());

    // Verify Web DOM bundle emitted `hostModule("ui-data-grid", ...)` with native structured props and multi-arg handlers
    // WITHOUT requiring `[modules]` or `allow_host_features`.
    let module_js = fs::read_to_string(out_dir.join("web-dom/bundle.mjs")).unwrap();
    assert!(module_js.contains("hostModule(\"ui-data-grid\""), "{module_js}");
    assert!(module_js.contains("hostModule(\"ui-chart\""), "{module_js}");
    assert!(module_js.contains("\"columns\": () => ("), "{module_js}");
    assert!(module_js.contains("\"on_select\": (e) =>"), "{module_js}");
    assert!(module_js.contains("\"on_sort\": (e) =>"), "{module_js}");
    assert!(module_js.contains("Array.isArray(e) ? e : (e === undefined ? [] : [e])"), "{module_js}");
    assert!(module_js.contains("\"on_load_more\": (e) =>"), "{module_js}");
}

#[test]
fn exported_bounded_operations_compile_bundle_verify_and_run_deterministically() {
    let tmp = TempDir::new("exported-operations");
    let drafts_dir = tmp.path.join("packages/drafts");
    let exp_dir = tmp.path.join("packages/experiments");
    let app_dir = tmp.path.join("tool");
    let archive_path = tmp.path.join("tool.nux");
    fs::create_dir_all(&drafts_dir).unwrap();
    fs::create_dir_all(&exp_dir).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    fs::write(
        drafts_dir.join("nux.toml"),
        r#"[lib]
name = "acme/drafts"
version = "1.0.0"
host = "acme/workspace@1"
"#,
    )
    .unwrap();
    fs::write(
        drafts_dir.join("main.pr"),
        r#"shape Scope
  mode: enum<"live", "draft">
  draft_head: number

resource scope: Scope  needs drafts.read

shape OpenReview
  ok: boolean

send openReview(): OpenReview  needs drafts.review_ui, host_ui, draft
"#,
    )
    .unwrap();

    fs::write(
        exp_dir.join("nux.toml"),
        r#"[lib]
name = "acme/experiments"
version = "1.0.0"
host = "acme/workspace@1"
"#,
    )
    .unwrap();
    fs::write(
        exp_dir.join("main.pr"),
        r#"shape Variant
  id: string
  name: string
  percentage: number
  is_holdout: boolean

shape ExperimentDetail
  id: string
  name: string
  variants: Variant[]

shape StageOutcome
  ok: boolean
  new_head: number

source get(head: number, id: string): option<ExperimentDetail>  needs experiments.read

send stageWeights(head: number, id: string, pct: number): StageOutcome  needs experiments.stage, draft
"#,
    )
    .unwrap();

    fs::write(
        app_dir.join("nux.toml"),
        r#"[app]
name = "offer-review"
version = "1.0.0"
host = "acme/workspace@1"
catalog = "standalone"
budget = "workspace-tool"

[capabilities]
required = ["drafts.read", "experiments.read", "experiments.stage"]

[dependencies]
"acme/drafts" = { path = "../packages/drafts" }
"acme/experiments" = { path = "../packages/experiments" }
"#,
    )
    .unwrap();

    fs::write(
        app_dir.join("main.pr"),
        r#"use scope from "acme/drafts"
use Variant, ExperimentDetail, StageOutcome, get, stageWeights from "acme/experiments"

shape ProjectedVariant
  id: string
  percentage: number

shape SplitSummary
  found: boolean
  mode: enum<"live", "draft">
  variant_count: number
  total_percentage: number
  allocation_valid: boolean
  holdout_count: number
  variants: ProjectedVariant[]

fn is_valid_total(total: number): boolean = total == 100

// Summarize variant allocation splits for an Experiment in the active scope.
export operation summarize_splits(experiment_id: string): SplitSummary
  needs drafts.read, experiments.read
  let detail = get(head=scope.draft_head, id=experiment_id)
  match detail
    case none
      SplitSummary(
        found=false,
        mode=scope.mode,
        variant_count=0,
        total_percentage=0,
        allocation_valid=false,
        holdout_count=0,
        variants=[]
      )
    case some(item)
      let sorted = sort_by(item.variants, v => v.id, "asc")
      let projected = map(sorted, v => ProjectedVariant(id=v.id, percentage=v.percentage))
      let total = round(sum(sorted, v => v.percentage), 2)
      let holdouts = length(filter(sorted, v => v.is_holdout))
      SplitSummary(
        found=true,
        mode=scope.mode,
        variant_count=length(projected),
        total_percentage=total,
        allocation_valid=is_valid_total(total),
        holdout_count=holdouts,
        variants=projected
      )

// Stage an experiment weight update into the active Draft.
export operation stage_default_weight(experiment_id: string, pct: number): StageOutcome
  needs drafts.read, experiments.stage, draft
  let outcome = stageWeights(head=scope.draft_head, id=experiment_id, pct=pct)
  outcome

routes nav
  home "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen(mode=scope.mode)

component Screen
  props
    mode: enum<"live", "draft">
  view
    column
      text `Mode: ${mode}`
"#,
    )
    .unwrap();

    // 1. Check and build `.nux` archive with `--web-dom` and Ed25519 signing.
    let (check_code, check_out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(check_code, CLEAN, "exported operations check failed:\n{check_out}");

    let kp = nux_bundle_verify::SigningKeyPair::from_seed([0x42; 32]).unwrap();
    let key_path = tmp.path.join("signing.key");
    fs::write(&key_path, kp.to_pkcs8_pem()).unwrap();

    let (build_code, build_out) = call(&[
        "build",
        app_dir.to_str().unwrap(),
        archive_path.to_str().unwrap(),
        "--web-dom",
        "--archive",
        "--sign-key",
        key_path.to_str().unwrap(),
        "--key-id",
        "ops-test",
        "--created-at",
        "2026-12-22T00:00:00Z",
        "--signed-at",
        "2026-12-22T00:00:00Z",
    ]);
    assert_eq!(build_code, CLEAN, "exported operations build failed:\n{build_out}");

    // 2. Verify signed `.nux` archive via `nux-bundle-verify`.
    let archive_bytes = fs::read(&archive_path).unwrap();
    let pinned = [nux_bundle_verify::PinnedKey::with_id("ops-test", kp.public_key())];
    let verified = nux_bundle_verify::verify_and_extract_archive_bundle(
        &archive_bytes,
        &pinned,
        &nux_bundle_verify::VerifyPolicy {
            expected_host: Some("acme/workspace@1".to_owned()),
            allowed_capabilities: Some(vec![
                "drafts.read".to_owned(),
                "experiments.read".to_owned(),
                "experiments.stage".to_owned(),
            ]),
            ..Default::default()
        },
    )
    .expect("archive with operations.json and SKILL.md must verify");

    assert_eq!(verified.manifest.exported_operations.len(), 2);
    assert_eq!(verified.manifest.exported_operations[0].name, "stage_default_weight");
    assert_eq!(verified.manifest.exported_operations[0].mode, "stage_draft");
    assert_eq!(
        verified.manifest.exported_operations[0].required_capabilities,
        vec!["drafts.read", "experiments.stage"]
    );
    assert_eq!(verified.manifest.exported_operations[1].name, "summarize_splits");
    assert_eq!(verified.manifest.exported_operations[1].mode, "read");
    assert_eq!(
        verified.manifest.exported_operations[1].required_capabilities,
        vec!["drafts.read", "experiments.read"]
    );
    assert!(verified.manifest.operations.is_some());
    assert!(verified.manifest.generated_skill_md.is_some());

    let ops_json = std::str::from_utf8(verified.files.get("operations.json").unwrap()).unwrap();
    assert!(ops_json.contains("\"format\":\"nux.operations.v1\""), "{ops_json}");
    assert!(ops_json.contains("\"ops/summarize_splits\""), "{ops_json}");
    assert!(ops_json.contains("\"ops/stage_default_weight\""), "{ops_json}");
    assert!(ops_json.contains("\"op\":\"sort_by\""), "{ops_json}");
    assert!(ops_json.contains("\"op\":\"project\""), "{ops_json}");
    assert!(ops_json.contains("\"op\":\"count_where\""), "{ops_json}");
    assert!(ops_json.contains("\"op\":\"round\""), "{ops_json}");
    assert!(ops_json.contains("\"op\":\"sum\""), "{ops_json}");

    let skill_md = std::str::from_utf8(verified.files.get("SKILL.md").unwrap()).unwrap();
    assert!(skill_md.contains("### `summarize_splits` (mode: `read`)"), "{skill_md}");
    assert!(skill_md.contains("### `stage_default_weight` (mode: `stage_draft`)"), "{skill_md}");

    // 3. Verify `host_ui` extern is statically refused inside `export operation`.
    let bad_dir = tmp.path.join("bad-tool");
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(
        bad_dir.join("nux.toml"),
        r#"[app]
name = "bad-tool"
version = "1.0.0"
host = "acme/workspace@1"
catalog = "standalone"

[capabilities]
required = ["drafts.review_ui"]

[dependencies]
"acme/drafts" = { path = "../packages/drafts" }
"#,
    )
    .unwrap();
    fs::write(
        bad_dir.join("main.pr"),
        r#"use openReview from "acme/drafts"

shape Out
  ok: boolean

export operation bad(): Out
  let opened = openReview()
  Out(ok=opened.ok)

event client started()

component App
  on started
    done
  action done
    exit
"#,
    )
    .unwrap();
    let (bad_code, bad_out) = call(&["check", bad_dir.to_str().unwrap(), "--json"]);
    assert_ne!(bad_code, CLEAN);
    assert!(bad_out.contains("operation.host_ui"), "expected operation.host_ui, got:\n{bad_out}");

    // 4. Verify `--format delivery` refuses projects declaring `export operation`
    // so unbound `operations.json` / `SKILL.md` are never emitted outside a signed v2 manifest.
    let delivery_dir = tmp.path.join("delivery-out");
    let (del_code, del_out) = call(&[
        "build",
        app_dir.to_str().unwrap(),
        delivery_dir.to_str().unwrap(),
        "--format",
        "delivery",
    ]);
    assert_ne!(del_code, CLEAN, "delivery format must refuse export operation projects");
    assert!(
        del_out.contains("--format bundle"),
        "expected guidance to use --format bundle, got:\n{del_out}"
    );
    assert!(!delivery_dir.join("operations.json").exists());
}

#[test]
fn ui_library_package_checks_standalone_and_bundles_only_reachable_assets() {
    let tmp = TempDir::new("ui-lib-pkg");
    let kit_dir = tmp.path.join("packages/kit");
    let app_dir = tmp.path.join("app");
    let out_dir = tmp.path.join("dist.nux");
    fs::create_dir_all(kit_dir.join("components")).unwrap();
    fs::create_dir_all(kit_dir.join("fonts")).unwrap();
    fs::create_dir_all(kit_dir.join("logos")).unwrap();
    fs::create_dir_all(&app_dir).unwrap();

    // Minimal valid PNG header (32x32) and TTF sfnt header.
    let mut png_bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    png_bytes.extend(13u32.to_be_bytes());
    png_bytes.extend(b"IHDR");
    png_bytes.extend(32u32.to_be_bytes());
    png_bytes.extend(32u32.to_be_bytes());
    png_bytes.extend([8, 6, 0, 0, 0]);
    let ttf_bytes = b"\x00\x01\x00\x00\x00\x01\x00\x00\x00\x00\x00\x00".to_vec();

    fs::write(kit_dir.join("fonts/Brand.ttf"), &ttf_bytes).unwrap();
    fs::write(kit_dir.join("logos/mark.png"), &png_bytes).unwrap();
    fs::write(kit_dir.join("logos/unused.png"), &png_bytes).unwrap();

    fs::write(
        kit_dir.join("nux.toml"),
        "[lib]\nname = \"acme/kit\"\nversion = \"1.0.0\"\nroot = \"brand\"\n",
    )
    .unwrap();
    fs::write(
        kit_dir.join("brand.pr"),
        "\
export theme
  primary = \"light-dark(#2563EB, #60A5FA)\"
  surface = \"light-dark(#FFFFFF, #111827)\"

font \"BrandSans\"
  400 = \"fonts/Brand.ttf\"

export style primary-btn
  padding=\"12 20\"
  border-radius=12
  background-color=\"primary\"
  color=\"surface\"
",
    )
    .unwrap();
    fs::write(
        kit_dir.join("components/primary-button.pr"),
        "\
use primary-btn from \"../brand\"

export component PrimaryButton
  props
    label: string
    pressed: action
  view
    button class=primary-btn press=pressed
      row gap=8 align-items=\"center\"
        image \"logos/mark.png\" width=18 height=18
        text label font-family=\"BrandSans\"

preview \"Default\"
  PrimaryButton(label=\"Continue\")
",
    )
    .unwrap();

    // 1. Standalone `nux check` succeeds directly on the `[lib]` folder (including its `preview`).
    let (lib_code, lib_out) = call(&["check", kit_dir.to_str().unwrap()]);
    assert_eq!(lib_code, CLEAN, "standalone `[lib]` nux check failed:\n{lib_out}");

    // 2. `nux test` refuses `[lib]` cleanly and points to `nux check`.
    let (lib_test_code, lib_test_out) = call(&["test", kit_dir.to_str().unwrap()]);
    assert_ne!(lib_test_code, CLEAN);
    assert!(lib_test_out.contains("nux check"), "expected nux check guidance:\n{lib_test_out}");

    // 3. Consuming `[app]` with `theme from "acme/kit"` checks and builds (with `--web-dom`),
    //    bundling ONLY reachable `@pkg/acme/kit/*` assets (never `logos/unused.png`).
    fs::write(
        app_dir.join("nux.toml"),
        "\
[app]
name = \"kit-consumer\"
version = \"1.0.0\"

[dependencies]
\"acme/kit\" = { path = \"../packages/kit\" }
",
    )
    .unwrap();
    fs::write(
        app_dir.join("main.pr"),
        "\
use PrimaryButton from \"acme/kit/components/primary-button\"

theme from \"acme/kit\"
  primary = #7C3AED

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(done=done)

component Home
  props
    done: action
  view
    column background-color=\"surface\" padding=16
      PrimaryButton(label=\"Start\", pressed=done)
",
    )
    .unwrap();

    let (app_check_code, app_check_out) = call(&["check", app_dir.to_str().unwrap()]);
    assert_eq!(app_check_code, CLEAN, "consuming app nux check failed:\n{app_check_out}");

    let (build_code, build_out) = call(&[
        "build",
        app_dir.to_str().unwrap(),
        out_dir.to_str().unwrap(),
        "--web-dom",
    ]);
    assert_eq!(build_code, CLEAN, "consuming app nux build --web-dom failed:\n{build_out}");

    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("@pkg/acme/kit/fonts/Brand.ttf"),
        "manifest must include reachable library font:\n{manifest}"
    );
    assert!(
        manifest.contains("@pkg/acme/kit/logos/mark.png"),
        "manifest must include reachable library logo:\n{manifest}"
    );
    assert!(
        !manifest.contains("unused.png"),
        "manifest must NOT bundle unreachable library asset:\n{manifest}"
    );
}
