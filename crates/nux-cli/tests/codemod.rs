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
