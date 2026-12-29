#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nux_cli::{CLEAN, REFUSED, WRONG, run};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let n = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "nux-cli-codemod-{label}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn invoke(args: &[&str]) -> (i32, String) {
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = run(&os_args, &mut out);
    (code, String::from_utf8(out).expect("utf8 output"))
}

#[test]
fn nux_fix_dry_run_and_write_makes_folder_pass_check() {
    let dir = temp_dir("fix");
    let main_pr = dir.join("main.pr");
    fs::write(
        &main_pr,
        "-- old comment\nroutes nav\n  home \"/\"\n\nevent client started()\n\ntheme\n  ink = #111111 dark #FFFFFF\n\ncomponent Main\n  on started\n    open\n\n  action open\n    nav = push(nav, path(\"home\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Home()\n\ncomponent Home\n  view\n    text \"Hello\" color=\"ink\"\n",
    )
    .expect("write main.pr");

    let path_str = dir.to_str().expect("utf8 path");

    // Dry-run reports diff and leaves file untouched on disk.
    let (code, dry_out) = invoke(&["fix", path_str]);
    assert_eq!(code, CLEAN, "dry-run output:\n{dry_out}");
    assert!(dry_out.contains("Would update 1 file(s)"));
    assert!(dry_out.contains("+// old comment"));
    assert!(
        fs::read_to_string(&main_pr)
            .expect("read")
            .starts_with("-- old comment"),
        "dry-run must not modify file"
    );

    // `--write` saves fixes in place and `nux check` passes.
    let (code, write_out) = invoke(&["fix", path_str, "--write", "--json"]);
    assert_eq!(code, CLEAN, "write output:\n{write_out}");
    let parsed: serde_json::Value = serde_json::from_str(&write_out).expect("json");
    assert_eq!(parsed["wrote"], true);
    assert_eq!(parsed["clean"], true);
    assert_eq!(parsed["files_changed"], 1);

    let (check_code, check_out) = invoke(&["check", path_str]);
    assert_eq!(check_code, CLEAN, "post-fix nux check failed:\n{check_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_migrate_lists_and_upgrades_pr_and_markdown_fences() {
    let (list_code, list_json) = invoke(&["migrate", "--list", "--json"]);
    assert_eq!(list_code, CLEAN);
    let listed: serde_json::Value = serde_json::from_str(&list_json).expect("list json");
    let ids: Vec<&str> = listed["codemods"]
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert!(ids.contains(&"syntax-fixes"));
    assert!(ids.contains(&"dedupe-uses"));

    let dir = temp_dir("migrate");
    let pr = dir.join("main.pr");
    let md = dir.join("SKILL.md");
    fs::write(
        &pr,
        "use device from \"nux/app\"\nuse device, navigate from \"nux/app\"\n\ncomponent Main\n  view\n    text \"ok\"\n",
    )
    .expect("write pr");
    fs::write(
        &md,
        "# Skill\n\n```primer\n-- old doc comment\ncomponent Demo\n  view\n    text \"hi\"\n```\n\n```primer refused=comment.dashes\n-- untouched negative example\n```\n",
    )
    .expect("write md");

    let dir_str = dir.to_str().expect("utf8 path");

    // Run `dedupe-uses` with `--verify --write`.
    let (code, out) = invoke(&["migrate", "dedupe-uses", dir_str, "--verify", "--write"]);
    assert_eq!(code, CLEAN, "dedupe-uses output:\n{out}");
    assert_eq!(
        fs::read_to_string(&pr).expect("read pr"),
        "use device, navigate from \"nux/app\"\n\ncomponent Main\n  view\n    text \"ok\"\n"
    );

    // Run `syntax-fixes` with `--markdown --verify --write`.
    let (md_code, md_out) = invoke(&[
        "migrate",
        "syntax-fixes",
        dir_str,
        "--markdown",
        "--verify",
        "--write",
        "--json",
    ]);
    assert_eq!(md_code, CLEAN, "syntax-fixes output:\n{md_out}");
    let md_json: serde_json::Value = serde_json::from_str(&md_out).expect("md json");
    assert_eq!(md_json["wrote"], true);
    assert_eq!(md_json["markdown_blocks_scanned"], 1);
    assert_eq!(md_json["markdown_blocks_changed"], 1);

    let updated_md = fs::read_to_string(&md).expect("read md");
    assert!(updated_md.contains("// old doc comment\n"));
    assert!(updated_md.contains("-- untouched negative example\n"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_migrate_reports_unknown_codemod_and_missing_paths() {
    let (code, out) = invoke(&["migrate", "does-not-exist", "."]);
    assert_eq!(code, WRONG);
    assert!(out.contains("unknown codemod"));

    let (code2, _) = invoke(&["fix", "/nonexistent/primer/dir/xyz"]);
    assert_eq!(code2, WRONG);

    let dir = temp_dir("unfixable");
    fs::write(dir.join("main.pr"), "component Main\n  view\n    text unknown_var\n").expect("write");
    let (code3, _) = invoke(&["fix", dir.to_str().expect("path")]);
    assert_eq!(code3, REFUSED);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_migrate_verify_catches_new_parser_refusals_in_pr_and_markdown() {
    let dir = temp_dir("verify-new-refusals");
    let pr = dir.join("main.pr");
    let md = dir.join("GUIDE.md");
    // Replacing `if ready then 123` swaps `line.if_then` for `syntax.expected` (same count 1 -> 1).
    let bad_pr = "component Main\n  view\n    if ready then 123\n";
    let bad_md = "# Guide\n\n```primer\ncomponent Main\n  view\n    if ready then 123 else 456\n```\n";
    fs::write(&pr, bad_pr).expect("write pr");
    fs::write(&md, bad_md).expect("write md");

    let pr_str = pr.to_str().expect("path");
    let (code, out) = invoke(&["migrate", "syntax-fixes", pr_str, "--verify", "--write"]);
    assert_eq!(code, REFUSED, "must reject newly introduced parser refusal:\n{out}");
    assert!(out.contains("introduced parser refusal"));
    assert_eq!(fs::read_to_string(&pr).expect("read"), bad_pr, "must not write failed verify");

    let md_str = md.to_str().expect("path");
    let (md_code, md_out) = invoke(&[
        "migrate",
        "syntax-fixes",
        md_str,
        "--markdown",
        "--verify",
        "--write",
    ]);
    assert_eq!(md_code, REFUSED, "must verify markdown fences:\n{md_out}");
    assert!(md_out.contains("introduced parser refusal"));
    assert_eq!(fs::read_to_string(&md).expect("read"), bad_md, "must not write failed md verify");

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn nux_migrate_writes_distinct_files_even_when_display_paths_collide() {
    let dir = temp_dir("backslash-collision");
    let sub = dir.join("d");
    fs::create_dir_all(&sub).expect("mkdir d");
    let nested = sub.join("t.pr");
    let literal_backslash = dir.join("d\\t.pr");
    fs::write(&nested, "-- nested\n").expect("write nested");
    fs::write(&literal_backslash, "-- backslash\n").expect("write backslash");

    let dir_str = dir.to_str().expect("dir");
    let (code, out) = invoke(&["migrate", "syntax-fixes", dir_str, "--write"]);
    assert_eq!(code, CLEAN, "migrate output:\n{out}");
    assert_eq!(fs::read_to_string(&nested).expect("read nested"), "// nested\n");
    assert_eq!(
        fs::read_to_string(&literal_backslash).expect("read backslash"),
        "// backslash\n"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_fix_no_warnings_still_refuses_emission_errors() {
    let dir = temp_dir("emit-refusal");
    fs::write(
        dir.join("main.pr"),
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent Main\n  state flag = true\n\n  on started\n    open\n\n  action open\n    nav = push(nav, path(\"home\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Home(flag=flag)\n\ncomponent Home\n  props\n    flag: boolean\n  view\n    text `flag is ${flag}`\n",
    )
    .expect("write");

    let (code, out) = invoke(&["fix", dir.to_str().expect("path"), "--no-warnings", "--json"]);
    assert_eq!(code, REFUSED, "output:\n{out}");
    let parsed: serde_json::Value = serde_json::from_str(&out).expect("json");
    assert_eq!(parsed["clean"], false);
    assert!(parsed["remaining_refusals"].as_u64().unwrap_or(0) >= 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn capabilities_v1_and_nux_fix_upgrade_library_and_export_operations_end_to_end() {
    let dir = temp_dir("capabilities-v1-e2e");
    let lib_dir = dir.join("packages/drafts");
    let app_dir = dir.join("tool");
    fs::create_dir_all(&lib_dir).expect("mkdir lib");
    fs::create_dir_all(&app_dir).expect("mkdir tool");

    fs::write(
        lib_dir.join("nux.toml"),
        "[lib]\nname = \"acme/drafts\"\nversion = \"1.0.0\"\nhost = \"acme/workspace@1\"\n",
    )
    .expect("write lib toml");
    fs::write(
        lib_dir.join("main.pr"),
        "\
shape Scope
  head: number

// Active workspace scope.
// @capability drafts.read effect=read draft_required=false
resource client scope: Scope

// Stages a bump into the active draft.
// @capability drafts.stage effect=stage_draft draft_required=true
send client bump(head: number): Scope
",
    )
    .expect("write lib pr");

    fs::write(
        app_dir.join("nux.toml"),
        "\
[app]
name = \"cap-tool\"
version = \"1.0.0\"
host = \"acme/workspace@1\"
catalog = \"sandboxed\"

[capabilities]
required = [\"drafts.read\", \"drafts.stage\"]

[dependencies]
\"acme/drafts\" = { path = \"../packages/drafts\" }
",
    )
    .expect("write app toml");
    fs::write(
        app_dir.join("main.pr"),
        "\
use Scope, scope, bump from \"acme/drafts\"

shape Out
  ok: boolean

export operation apply_bump(): Scope
  let next = bump(head=scope.head)
  next

export operation pure_check(): Out
  needs
    drafts.read
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
",
    )
    .expect("write app pr");

    // 1. Migrate legacy `// @capability` comments in the library package.
    let (mig_code, mig_out) = invoke(&[
        "migrate",
        "capabilities-v1",
        lib_dir.to_str().expect("path"),
        "--verify",
        "--write",
    ]);
    assert_eq!(mig_code, CLEAN, "migrate failed:\n{mig_out}");
    let migrated_lib = fs::read_to_string(lib_dir.join("main.pr")).expect("read lib");
    assert!(
        migrated_lib.contains("// Active workspace scope.\nresource scope: Scope  needs drafts.read"),
        "expected preserved doc comment and needs clause:\n{migrated_lib}"
    );
    assert!(
        migrated_lib.contains("// Stages a bump into the active draft.\nsend bump(head: number): Scope  needs drafts.stage, draft"),
        "expected preserved doc comment and needs clause:\n{migrated_lib}"
    );
    assert!(!migrated_lib.contains("@capability"), "{migrated_lib}");

    // 2. `nux fix --write` on the tool auto-populates missing `needs` on `apply_bump`
    //    AND prunes the unused indented `needs` block on `pure_check`.
    let app_str = app_dir.to_str().expect("path");
    let (fix_code, fix_out) = invoke(&["fix", app_str, "--write", "--json"]);
    assert_eq!(fix_code, CLEAN, "nux fix failed:\n{fix_out}");
    let fixed_app = fs::read_to_string(app_dir.join("main.pr")).expect("read app");
    assert!(
        fixed_app.contains("export operation apply_bump(): Scope  needs drafts.read, drafts.stage, draft"),
        "expected populated needs on apply_bump:\n{fixed_app}"
    );
    assert!(
        fixed_app.contains("export operation pure_check(): Out\n  Out(ok=true)"),
        "expected cleanly deleted indented needs block on pure_check:\n{fixed_app}"
    );

    // 3. Final `nux check` passes clean with zero refusals and zero warnings.
    let (check_code, check_out) = invoke(&["check", app_str, "--json"]);
    assert_eq!(check_code, CLEAN, "post-fix check failed:\n{check_out}");
    let check_json: serde_json::Value = serde_json::from_str(&check_out).expect("json");
    assert_eq!(check_json["warnings"].as_array().map(Vec::len), Some(0), "{check_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn capabilities_v1_migrates_here_and_not_here_and_passes_nux_check() {
    let dir = temp_dir("capabilities-v1-here");
    let main_pr = dir.join("main.pr");
    fs::write(
        &main_pr,
        "\
routes nav
  offer \"/\"

event client started()

component App
  state ready = false  persist

  on started
    arm

  task greet  when here
    change(show)

  task show_when_ready  when ready and here
    after(5m, show)

  task lapse  when ready and not here
    after(6h, give_up)

  action arm
    ready = true

  action show
    nav = push(nav, path(\"offer\"))

  action give_up
    ready = false

  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  view
    text \"Offer\"
",
    )
    .expect("write main.pr");

    let dir_str = dir.to_str().expect("path");
    let (mig_code, mig_out) = invoke(&["migrate", "capabilities-v1", dir_str, "--verify", "--write"]);
    assert_eq!(mig_code, CLEAN, "migrate failed:\n{mig_out}");

    let migrated = fs::read_to_string(&main_pr).expect("read migrated");
    assert!(migrated.contains("use app from \"nux/app\""), "{migrated}");
    assert!(migrated.contains("task greet  needs ui"), "{migrated}");
    assert!(migrated.contains("task show_when_ready  when ready  needs ui"), "{migrated}");
    assert!(migrated.contains("task lapse  when ready and not app.open"), "{migrated}");
    assert!(!migrated.contains("here"), "{migrated}");

    let (check_code, check_out) = invoke(&["check", dir_str]);
    assert_eq!(check_code, CLEAN, "post-migrate check failed:\n{check_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unwrap_some_v1_cli_migrates_external_widgets_and_preserves_zero_semantic_diff() {
    let dir = temp_dir("unwrap-some-v1-e2e");
    let lib_dir = dir.join("packages/ui");
    let app_dir = dir.join("tool");
    let before_dir = dir.join("tool_before");
    fs::create_dir_all(&lib_dir).expect("mkdir lib");
    fs::create_dir_all(&app_dir).expect("mkdir tool");
    fs::create_dir_all(&before_dir).expect("mkdir before");

    fs::write(
        lib_dir.join("nux.toml"),
        "[lib]\nname = \"acme/ui\"\nversion = \"1.0.0\"\nhost = \"acme/workspace@1\"\n",
    )
    .expect("write lib toml");
    fs::write(
        lib_dir.join("main.pr"),
        "\
export tag ui-badge host=\"acme-ui\"
  label: string
  subtitle: option<string>
  active: option<boolean>

export source overview(window_days: number, store: option<string>): number  needs analytics.read
export source churn(window_days: number, store: option<string>): number  needs analytics.read
",
    )
    .expect("write lib pr");

    let app_toml = "\
[app]
name = \"demo-tool\"
version = \"1.0.0\"
host = \"acme/workspace@1\"
catalog = \"sandboxed\"

[capabilities]
required = [\"analytics.read\"]

[dependencies]
\"acme/ui\" = { path = \"../packages/ui\" }
";
    let app_pr = "\
use ui-badge, overview, churn from \"acme/ui\"

shape Summary
  total: number
  note: option<string>

export operation summarize(window_days: number): Summary  needs analytics.read
  let a = overview(window_days=window_days, store=some(\"ios\"))
  let b = churn(window_days=window_days, store=some(\"ios\"))
  let note: option<string> = some(\"ok\")
  Summary(total=a + b, note=note)

fn map_opt(): option<string>[] = map([\"x\"], s => some(s))

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Panel

component Panel
  state opt: option<string> = some(\"init\")
  state untyped = some(\"keep\")
  derive eq_keep = opt == some(\"init\")
  derive coal_keep = opt ?? some(\"fallback\")
  derive mapped = map_opt()
  derive shown = opt ?? \"\"
  view
    column
      ui-badge label=\"MRR\" subtitle=some(\"30d\") active=some(opt != none)
      text shown
";
    fs::write(app_dir.join("nux.toml"), app_toml).expect("write app toml");
    fs::write(app_dir.join("main.pr"), app_pr).expect("write app pr");
    fs::write(before_dir.join("nux.toml"), app_toml).expect("write before toml");
    fs::write(before_dir.join("main.pr"), app_pr).expect("write before pr");

    // 1. `--list` advertises `unwrap-some-v1`.
    let (list_code, list_out) = invoke(&["migrate", "--list", "--json"]);
    assert_eq!(list_code, CLEAN);
    let listed: serde_json::Value = serde_json::from_str(&list_out).expect("list json");
    let ids: Vec<&str> = listed["codemods"]
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|v| v["id"].as_str())
        .collect();
    assert!(ids.contains(&"unwrap-some-v1"), "{ids:?}");

    let app_str = app_dir.to_str().expect("path");
    let before_str = before_dir.to_str().expect("path");

    // 2. Dry-run `--diff` does not touch disk and previews the unwraps.
    let (dry_code, dry_out) = invoke(&["migrate", "unwrap-some-v1", app_str, "--diff"]);
    assert_eq!(dry_code, CLEAN, "dry-run failed:\n{dry_out}");
    assert!(dry_out.contains("-      ui-badge label=\"MRR\" subtitle=some(\"30d\") active=some(opt != none)"), "{dry_out}");
    assert!(dry_out.contains("+      ui-badge label=\"MRR\" subtitle=\"30d\" active=(opt != none)"), "{dry_out}");
    assert_eq!(fs::read_to_string(app_dir.join("main.pr")).expect("read"), app_pr);

    // 3. `--write --verify --json` applies edits, verifies post-compile + idempotence + empty semantic diff.
    let (write_code, write_out) =
        invoke(&["migrate", "unwrap-some-v1", app_str, "--write", "--verify", "--json"]);
    assert_eq!(write_code, CLEAN, "write failed:\n{write_out}");
    let write_json: serde_json::Value = serde_json::from_str(&write_out).expect("json");
    assert_eq!(write_json["codemod"], "unwrap-some-v1");
    assert_eq!(write_json["wrote"], true);
    assert_eq!(write_json["files_changed"], 1);

    let after_pr = fs::read_to_string(app_dir.join("main.pr")).expect("read after");
    assert!(after_pr.contains("store=\"ios\""), "{after_pr}");
    assert!(after_pr.contains("let note: option<string> = \"ok\""), "{after_pr}");
    assert!(after_pr.contains("state opt: option<string> = \"init\""), "{after_pr}");
    assert!(after_pr.contains("map([\"x\"], s => s)"), "{after_pr}");
    assert!(after_pr.contains("ui-badge label=\"MRR\" subtitle=\"30d\" active=(opt != none)"), "{after_pr}");
    // Necessary `some(...)` calls preserved:
    assert!(after_pr.contains("state untyped = some(\"keep\")"), "{after_pr}");
    assert!(after_pr.contains("derive eq_keep = opt == some(\"init\")"), "{after_pr}");
    assert!(after_pr.contains("derive coal_keep = opt ?? some(\"fallback\")"), "{after_pr}");

    // 4. Second run is strictly idempotent (0 changes).
    let (idem_code, idem_out) =
        invoke(&["migrate", "unwrap-some-v1", app_str, "--verify", "--json"]);
    assert_eq!(idem_code, CLEAN, "idempotent pass failed:\n{idem_out}");
    let idem_json: serde_json::Value = serde_json::from_str(&idem_out).expect("json");
    assert_eq!(idem_json["files_changed"], 0, "{idem_out}");

    // 5. `nux diff` confirms ZERO semantic drift between before and after.
    let (diff_code, diff_out) = invoke(&["diff", before_str, app_str, "--json"]);
    assert_eq!(diff_code, CLEAN, "nux diff failed:\n{diff_out}");
    let diff_json: serde_json::Value = serde_json::from_str(&diff_out).expect("diff json");
    assert_eq!(diff_json["entries"].as_array().map(Vec::len), Some(0), "{diff_out}");
    assert_eq!(diff_json["capabilities"]["added"].as_array().map(Vec::len), Some(0), "{diff_out}");
    assert_eq!(diff_json["capabilities"]["removed"].as_array().map(Vec::len), Some(0), "{diff_out}");

    // 6. `nux check --advisories` and `--advisories --json` surface independent server-read advisories non-blockingly.
    let (check_text_code, check_text_out) = invoke(&["check", app_str, "--advisories"]);
    assert_eq!(check_text_code, CLEAN, "check --advisories failed:\n{check_text_out}");
    assert!(check_text_out.contains("independent server-read"), "{check_text_out}");
    assert!(check_text_out.contains("summarize"), "{check_text_out}");

    let (check_json_code, check_json_out) = invoke(&["check", app_str, "--advisories", "--json"]);
    assert_eq!(check_json_code, CLEAN, "check --advisories --json failed:\n{check_json_out}");
    let check_json: serde_json::Value = serde_json::from_str(&check_json_out).expect("check json");
    assert_eq!(check_json["warnings"].as_array().map(Vec::len), Some(0), "{check_json_out}");
    let reads = check_json["advisories"]["independent_server_reads"]
        .as_array()
        .expect("advisories.independent_server_reads");
    assert_eq!(reads.len(), 1, "{check_json_out}");
    assert_eq!(reads[0]["file"], "main.pr");
    assert_eq!(reads[0]["container_kind"], "operation");
    assert_eq!(reads[0]["container_name"], "summarize");
    assert_eq!(reads[0]["eligible_for_future_parallelism"], true);
    assert_eq!(reads[0]["calls"].as_array().map(Vec::len), Some(2));

    // 7. `nux ask <folder> --advisories --json` and plain `nux ask <folder> --json` surface advisories cleanly.
    let (ask_adv_code, ask_adv_out) = invoke(&["ask", app_str, "--advisories", "--json"]);
    assert_eq!(ask_adv_code, CLEAN, "ask --advisories failed:\n{ask_adv_out}");
    let ask_adv_json: serde_json::Value = serde_json::from_str(&ask_adv_out).expect("ask adv json");
    assert_eq!(
        ask_adv_json["advisories"]["independent_server_reads"][0]["container_name"],
        "summarize"
    );

    let (ask_plain_code, ask_plain_out) = invoke(&["ask", app_str, "--json"]);
    assert_eq!(ask_plain_code, CLEAN, "ask folder failed:\n{ask_plain_out}");
    let ask_plain_json: serde_json::Value = serde_json::from_str(&ask_plain_out).expect("ask json");
    assert_eq!(
        ask_plain_json["advisories"]["independent_server_reads"][0]["container_name"],
        "summarize"
    );

    // 8. `unwrap-some-v1` skips ignored directories (`node_modules/`, `.git/`, etc.) and rejects non-`.pr` files.
    let nm_dir = app_dir.join("node_modules");
    fs::create_dir_all(&nm_dir).expect("mkdir node_modules");
    let nm_pr = nm_dir.join("ignored.pr");
    let nm_original = "component Ignored\n  state opt: option<string> = some(\"untouched\")\n";
    fs::write(&nm_pr, nm_original).expect("write node_modules/ignored.pr");

    let (nm_code, nm_out) = invoke(&["migrate", "unwrap-some-v1", app_str, "--write", "--verify", "--json"]);
    assert_eq!(nm_code, CLEAN, "migration with node_modules failed:\n{nm_out}");
    let nm_json: serde_json::Value = serde_json::from_str(&nm_out).expect("nm json");
    assert_eq!(nm_json["files_changed"], 0, "node_modules file must not be changed:\n{nm_out}");
    assert_eq!(fs::read_to_string(&nm_pr).expect("read ignored.pr"), nm_original);

    let txt_file = dir.join("notes.txt");
    let txt_original = "component App\n  state opt: option<string> = some(\"stay\")\n";
    fs::write(&txt_file, txt_original).expect("write notes.txt");
    let (txt_code, txt_out) = invoke(&[
        "migrate",
        "unwrap-some-v1",
        txt_file.to_str().expect("txt path"),
        "--write",
    ]);
    assert_ne!(txt_code, CLEAN, "non-.pr file must be rejected:\n{txt_out}");
    assert_eq!(fs::read_to_string(&txt_file).expect("read txt"), txt_original);

    // 9. `nux ask` rejects `--standalone` / `--lib` / `--platform` on evaluation queries.
    let (eval_bad_code, eval_bad_out) = invoke(&["ask", app_str, "--bounds", "*", "--standalone"]);
    assert_eq!(eval_bad_code, 2, "expected CLI flag refusal:\n{eval_bad_out}");
    assert!(eval_bad_out.contains("--advisories"), "{eval_bad_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_callers_and_rename_handle_shorthand_aliases_disambiguation_and_capture() {
    let dir = temp_dir("callers-rename");
    let main_src = "\
use Badge as Pill from \"./badge\"
use EggsPage from \"./pages\"

routes nav
  home \"/\"
  other \"/other\"

event client started()

component App
  state flock = 3

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  view
    // keep flock comment intact
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        EggsPage(flock)
      if e.name == \"other\"
        Pill(label=\"flock\")
";
    let pages_src = "\
export component EggsPage
  props
    flock: number
  view
    column
      text `flock ${flock}`
      text \"flock\"
";
    let badge_src = "\
export component Badge
  props
    label: string
  view
    text label
";
    fs::write(dir.join("main.pr"), main_src).unwrap();
    fs::write(dir.join("pages.pr"), pages_src).unwrap();
    fs::write(dir.join("badge.pr"), badge_src).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. `nux callers` with ambiguous bare `flock` lists candidates and exits 1.
    let (amb_code, amb_out) = invoke(&["callers", dir_str, "flock", "--json"]);
    assert_eq!(amb_code, REFUSED, "ambiguous bare selector must exit 1:\n{amb_out}");
    let amb_json: serde_json::Value = serde_json::from_str(&amb_out).expect("json");
    assert_eq!(amb_json["error"].as_str(), Some("ambiguous"), "output:\n{amb_out}");
    assert_eq!(amb_json["candidates"].as_array().map(Vec::len), Some(2));

    // 2. `nux callers` with qualified `EggsPage.flock` returns definition + grouped refs.
    let (cal_code, cal_out) = invoke(&["callers", dir_str, "EggsPage.flock", "--json"]);
    assert_eq!(cal_code, CLEAN, "qualified callers must exit 0:\n{cal_out}");
    let cal_json: serde_json::Value = serde_json::from_str(&cal_out).expect("json");
    assert_eq!(cal_json["ok"].as_bool(), Some(true));
    assert_eq!(cal_json["definition"]["qualified_name"].as_str(), Some("EggsPage.flock"));
    assert_eq!(cal_json["definition"]["kind"].as_str(), Some("prop"));
    assert!(cal_json["groups"]["prop"].as_array().is_some_and(|a| !a.is_empty()));
    assert!(cal_json["groups"]["read"].as_array().is_some_and(|a| !a.is_empty()));

    // 3. `nux rename` preview-first (no `--write`): outputs diff and leaves disk untouched!
    let (prev_code, prev_out) = invoke(&["rename", dir_str, "EggsPage.flock", "egg_count"]);
    assert_eq!(prev_code, CLEAN, "preview rename must exit 0:\n{prev_out}");
    assert!(prev_out.contains("EggsPage(egg_count=flock)"), "{prev_out}");
    assert!(prev_out.contains("Re-run with `--write`"), "{prev_out}");
    assert_eq!(fs::read_to_string(dir.join("main.pr")).unwrap(), main_src);
    assert_eq!(fs::read_to_string(dir.join("pages.pr")).unwrap(), pages_src);

    // 4. `nux rename --write --json` renames `EggsPage.flock` -> `egg_count`,
    //    expanding shorthand prop while preserving comments & unrelated string literals.
    let (wr_code, wr_out) = invoke(&["rename", dir_str, "EggsPage.flock", "egg_count", "--write", "--json"]);
    assert_eq!(wr_code, CLEAN, "rename --write must exit 0:\n{wr_out}");
    let wr_json: serde_json::Value = serde_json::from_str(&wr_out).expect("json");
    assert_eq!(wr_json["ok"].as_bool(), Some(true));
    assert_eq!(wr_json["wrote"].as_bool(), Some(true));
    assert_eq!(wr_json["files_changed"].as_u64(), Some(2));
    let updated_main = fs::read_to_string(dir.join("main.pr")).unwrap();
    let updated_pages = fs::read_to_string(dir.join("pages.pr")).unwrap();
    assert!(updated_main.contains("EggsPage(egg_count=flock)"), "{updated_main}");
    assert!(updated_main.contains("// keep flock comment intact"), "{updated_main}");
    assert!(updated_main.contains("Pill(label=\"flock\")"), "{updated_main}");
    assert!(updated_pages.contains("text `flock ${egg_count}`"), "{updated_pages}");
    assert!(updated_pages.contains("text \"flock\""), "{updated_pages}");

    // 5. Rename `Badge` -> `Chip` with `--write`: updates `use Badge as Pill` -> `use Chip as Pill`,
    //    preserving local `Pill(...)` references!
    let (al_code, al_out) = invoke(&["rename", dir_str, "Badge", "Chip", "--write", "--json"]);
    assert_eq!(al_code, CLEAN, "rename aliased component must exit 0:\n{al_out}");
    let al_json: serde_json::Value = serde_json::from_str(&al_out).expect("json");
    assert_eq!(al_json["preserved_alias_refs"].as_u64(), Some(1));
    let updated_main2 = fs::read_to_string(dir.join("main.pr")).unwrap();
    assert!(updated_main2.contains("use Chip as Pill from \"./badge\""), "{updated_main2}");
    assert!(updated_main2.contains("Pill(label=\"flock\")"), "{updated_main2}");

    // 6. Invalid reserved rename refuses with exit 1 and touches nothing.
    let (bad_code, bad_out) = invoke(&["rename", dir_str, "App.flock", "if", "--write", "--json"]);
    assert_eq!(bad_code, REFUSED, "reserved keyword rename must exit 1:\n{bad_out}");
    let bad_json: serde_json::Value = serde_json::from_str(&bad_out).expect("json");
    assert_eq!(bad_json["ok"].as_bool(), Some(false));
    assert_eq!(bad_json["error"].as_str(), Some("invalid_identifier"));

    // 7. Folder compiles cleanly after all renames.
    let (chk_code, chk_out) = invoke(&["check", dir_str]);
    assert_eq!(chk_code, CLEAN, "post-rename nux check failed:\n{chk_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_callers_disambiguates_top_level_vs_member_with_file_selector() {
    let dir = temp_dir("callers-disambig");
    let main_src = "\
routes nav
  home \"/\"

derive count = 1

event client started()

component App
  state count = 0

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(n=count)

component Page
  props
    n: number
  view
    text `${n}`
";
    fs::write(dir.join("main.pr"), main_src).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. Bare `count` is ambiguous and prints copy-pasteable selectors (`main.pr::count`, `App.count`).
    let (amb_code, amb_out) = invoke(&["callers", dir_str, "count", "--json"]);
    assert_eq!(amb_code, REFUSED, "bare `count` must be ambiguous:\n{amb_out}");
    let amb_json: serde_json::Value = serde_json::from_str(&amb_out).expect("json");
    assert_eq!(amb_json["error"].as_str(), Some("ambiguous"));
    let names: Vec<&str> = amb_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["qualified_name"].as_str())
        .collect();
    assert!(names.contains(&"main.pr::count"), "expected `main.pr::count` hint: {names:?}");
    assert!(names.contains(&"App.count"), "expected `App.count` hint: {names:?}");

    // 2. `main.pr::count` resolves uniquely to top-level `derive` (fact).
    let (top_code, top_out) = invoke(&["callers", dir_str, "main.pr::count", "--json"]);
    assert_eq!(top_code, CLEAN, "`main.pr::count` must resolve cleanly:\n{top_out}");
    let top_json: serde_json::Value = serde_json::from_str(&top_out).expect("json");
    assert_eq!(top_json["definition"]["kind"].as_str(), Some("derive"));

    // 3. `App.count` resolves uniquely to component `state`.
    let (st_code, st_out) = invoke(&["callers", dir_str, "App.count", "--json"]);
    assert_eq!(st_code, CLEAN, "`App.count` must resolve cleanly:\n{st_out}");
    let st_json: serde_json::Value = serde_json::from_str(&st_out).expect("json");
    assert_eq!(st_json["definition"]["kind"].as_str(), Some("state"));

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn nux_rename_write_is_atomic_when_second_file_is_read_only() {
    use std::os::unix::fs::PermissionsExt;

    let dir = temp_dir("rename-atomic");
    let main_src = "\
use Item from \"./z\"

routes nav
  home \"/\"

event client started()

component App
  state cur = Item(title=\"a\")

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(title=cur.title)

component Page
  props
    title: string
  view
    text title
";
    let z_src = "\
export shape Item
  title: string
";
    let main_path = dir.join("main.pr");
    let z_path = dir.join("z.pr");
    fs::write(&main_path, main_src).unwrap();
    fs::write(&z_path, z_src).unwrap();

    // Mark the second file (`z.pr`) read-only so writing must fail without modifying `main.pr`.
    fs::set_permissions(&z_path, fs::Permissions::from_mode(0o444)).unwrap();

    let dir_str = dir.to_str().unwrap();
    let (code, out) = invoke(&["rename", dir_str, "Item", "Record", "--write", "--json"]);
    assert_ne!(code, CLEAN, "rename --write with read-only target must fail:\n{out}");
    assert_eq!(
        fs::read_to_string(&main_path).unwrap(),
        main_src,
        "first file `main.pr` must remain completely unmodified when `z.pr` is read-only"
    );
    assert_eq!(
        fs::read_to_string(&z_path).unwrap(),
        z_src,
        "read-only `z.pr` must remain unmodified"
    );
    // No temporary staging files left behind.
    let leftover_tmps: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".nux-rename-"))
        .collect();
    assert!(leftover_tmps.is_empty(), "leftover staging files: {leftover_tmps:?}");

    fs::set_permissions(&z_path, fs::Permissions::from_mode(0o644)).unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_callers_and_rename_disambiguate_same_owner_route_and_action_via_kind_prefix() {
    let dir = temp_dir("callers-kind-disambig");
    let main_src = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    home

  action home
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page

component Page
  action home
    text_ignored = 1
  state text_ignored = 0
  view
    text `${text_ignored}`
";
    fs::write(dir.join("main.pr"), main_src).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. `nux callers home` returns uniquely resolvable `route:App.home`, `action:App.home`, and `Page.home`.
    let (amb_code, amb_out) = invoke(&["callers", dir_str, "home", "--json"]);
    assert_eq!(amb_code, REFUSED, "bare `home` must be ambiguous:\n{amb_out}");
    let amb_json: serde_json::Value = serde_json::from_str(&amb_out).expect("json");
    let names: Vec<&str> = amb_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["qualified_name"].as_str())
        .collect();
    assert!(names.contains(&"route:App.home"), "expected route:App.home: {names:?}");
    assert!(names.contains(&"action:App.home"), "expected action:App.home: {names:?}");
    assert!(names.contains(&"Page.home"), "expected Page.home: {names:?}");

    // 1b. Filtered query `nux callers action:home --json` STILL checks the full symbol index
    //     so it suggests `action:App.home` (NOT ambiguous `App.home`) and `Page.home`!
    let (act_amb_code, act_amb_out) = invoke(&["callers", dir_str, "action:home", "--json"]);
    assert_eq!(act_amb_code, REFUSED, "`action:home` must be ambiguous:\n{act_amb_out}");
    let act_amb_json: serde_json::Value = serde_json::from_str(&act_amb_out).expect("json");
    let act_names: Vec<&str> = act_amb_json["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["qualified_name"].as_str())
        .collect();
    assert!(act_names.contains(&"action:App.home"), "must suggest `action:App.home`, not `App.home`: {act_names:?}");
    assert!(act_names.contains(&"Page.home"), "expected `Page.home`: {act_names:?}");

    // 2. Passing suggested `route:App.home` to `nux callers` resolves cleanly.
    let (rc_code, rc_out) = invoke(&["callers", dir_str, "route:App.home", "--json"]);
    assert_eq!(rc_code, CLEAN, "`route:App.home` must resolve cleanly:\n{rc_out}");
    let rc_json: serde_json::Value = serde_json::from_str(&rc_out).expect("json");
    assert_eq!(rc_json["definition"]["kind"].as_str(), Some("route"));

    // 3. Passing suggested `action:App.home` to `nux rename --write` renames only the action.
    let (rn_code, rn_out) = invoke(&["rename", dir_str, "action:App.home", "go_home", "--write", "--json"]);
    assert_eq!(rn_code, CLEAN, "`action:App.home` rename must succeed:\n{rn_out}");
    let updated = fs::read_to_string(dir.join("main.pr")).unwrap();
    assert!(updated.contains("action go_home"), "{updated}");
    assert!(updated.contains("  home \"/\""), "{updated}");

    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn nux_rename_write_rolls_back_owner_readonly_first_file_when_second_commit_fails() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    let dir = temp_dir("rename-rollback-0466");
    let main_src = "\
use Item from \"./z\"

routes nav
  home \"/\"

event client started()

component App
  state cur = Item(title=\"a\")

  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(title=cur.title)

component Page
  props
    title: string
  view
    text title
";
    let z_src = "\
export shape Item
  title: string
";
    let main_path = dir.join("main.pr");
    let z_path = dir.join("z.pr");
    fs::write(&main_path, main_src).unwrap();
    fs::write(&z_path, z_src).unwrap();

    // Exact macOS failure repro: first file (`main.pr`) is mode 0466 (owner lacks write bit,
    // so `fs::write` rollback would fail), second file (`z.pr`) is immutable (`chflags uchg`)
    // so committing the second file fails after `main.pr` has already been swapped!
    fs::set_permissions(&main_path, fs::Permissions::from_mode(0o466)).unwrap();
    let chflags_ok = Command::new("chflags")
        .arg("uchg")
        .arg(&z_path)
        .status()
        .is_ok_and(|s| s.success());
    if chflags_ok {
        let dir_str = dir.to_str().unwrap();
        let (code, out) = invoke(&["rename", dir_str, "Item", "Record", "--write", "--json"]);
        assert_ne!(code, CLEAN, "rename --write with immutable second file must fail:\n{out}");
        assert_eq!(
            fs::read_to_string(&main_path).unwrap(),
            main_src,
            "owner-readonly first file `main.pr` must be rolled back via backup rename"
        );
        assert_eq!(
            fs::read_to_string(&z_path).unwrap(),
            z_src,
            "immutable `z.pr` must remain unmodified"
        );
        let mode = fs::metadata(&main_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o466, "original permissions on `main.pr` must be preserved");
        let leftover: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".nux-rename-"))
            .collect();
        assert!(leftover.is_empty(), "no leftover temp/backup files: {leftover:?}");

        let _ = Command::new("chflags").arg("nouchg").arg(&z_path).status();
    }

    fs::set_permissions(&main_path, fs::Permissions::from_mode(0o644)).unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nux_callers_and_rename_tagged_enum_and_scoped_variant() {
    let dir = temp_dir("tagged-enum-codemod");
    let main_src = "\
enum Panel
  closed
  creating(draft: string)

enum Modal
  closed
  creating(title: string)

routes nav
  home \"/\"

event client opened()

component App
  state panel: Panel = creating(\"Notes\")
  state modal: Modal = Modal.creating(\"Ask\")
  derive open_panel = panel is creating

  on opened
    start

  action start
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Screen(panel=panel, modal=modal)

component Screen
  props
    panel: Panel
    modal: Modal
  view
    column
      match panel
        case closed => text \"Closed\"
        case creating(d) => text d
      match modal
        case closed => text \"MClosed\"
        case creating(t) => text t
";
    fs::write(dir.join("main.pr"), main_src).unwrap();
    let dir_str = dir.to_str().unwrap();

    // 1. `nux callers Panel.creating --json` reports definition kind `variant` and all Panel.creating refs.
    let (c_code, c_out) = invoke(&["callers", dir_str, "Panel.creating", "--json"]);
    assert_eq!(c_code, CLEAN, "callers Panel.creating must succeed:\n{c_out}");
    let c_json: serde_json::Value = serde_json::from_str(&c_out).expect("json");
    assert_eq!(c_json["definition"]["kind"].as_str(), Some("variant"));
    assert_eq!(c_json["definition"]["qualified_name"].as_str(), Some("Panel.creating"));
    let refs = c_json["references"].as_array().expect("references array");
    assert!(refs.len() >= 3, "expected constructor, `is`, and `match` refs for Panel.creating, got: {refs:?}");

    // 2. `nux rename Panel.creating authoring --write` rewrites Panel.creating only and preserves Modal.creating.
    let (r_code, r_out) = invoke(&["rename", dir_str, "Panel.creating", "authoring", "--write", "--json"]);
    assert_eq!(r_code, CLEAN, "rename Panel.creating -> authoring must succeed:\n{r_out}");
    let after = fs::read_to_string(dir.join("main.pr")).unwrap();
    assert!(after.contains("  authoring(draft: string)"), "{after}");
    assert!(after.contains("state panel: Panel = authoring(\"Notes\")"), "{after}");
    assert!(after.contains("panel is authoring"), "{after}");
    assert!(after.contains("case authoring(d) => text d"), "{after}");
    assert!(after.contains("  creating(title: string)"), "Modal.creating decl must stay untouched:\n{after}");
    assert!(after.contains("Modal.creating(\"Ask\")"), "Modal constructor must stay untouched:\n{after}");
    assert!(after.contains("case creating(t) => text t"), "Modal match must stay untouched:\n{after}");

    let _ = fs::remove_dir_all(&dir);
}
