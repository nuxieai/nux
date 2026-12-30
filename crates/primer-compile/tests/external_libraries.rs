//! Regression tests for Phase 2B external `.pr` declaration packages and
//! library-qualified client extern dispatch (`UNIV-8656`).

use primer_compile::{
    CatalogSpec, CheckOptions, ExternalPackages, Header, HostFeatures, check_in_with_packages,
    check_with_options, compile_with_tests_in_packages, emit, emit_for_host,
};
use primer_plan::{AdmissionBudget, AnsweredBy, Place};

const HEADER: Header<'static> = Header { app: "app", experience: "extlibs", version: 1 };

#[test]
fn external_package_supports_all_client_declarations_and_plain_optional_params() {
    let acme_account = "\
shape Account
  id: string
  tier: enum<\"free\", \"pro\">

resource current_account: Account  needs client
event client account_switched(id: string)
source lookup_profile(id: string, locale: option<string>): Account  needs client
send save_profile(id: string, label: option<string>): Account  needs client
send sync_badge(count: number)  needs client

derive is_pro = current_account.tier == \"pro\"

fn greeting(name: string): string = `Hi ${name}`
";
    let main = "\
use Account, current_account, account_switched, lookup_profile, save_profile, sync_badge, is_pro, greeting from \"acme/account\"

routes nav
  home \"/\"

component App
  resource profile = lookup_profile(id=current_account.id, locale=\"en\")
  mutation saved: Account
  derive label = is_pro ? greeting(current_account.id) : \"Guest\"
  on account_switched
    run
  action run
    send saved = save_profile(id=current_account.id, label=\"primary\")
    sync_badge(count=1)
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    text \"Ready\"
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/account", acme_account)],
        ..Default::default()
    };
    let checked = check_in_with_packages(&[("main.pr", main)], &[], &[], &[], external, "main")
        .unwrap_or_else(|r| panic!("external package program should check clean: {r:#?}"));

    // External library file is marked external=true, shipped=false.
    let ext_file = checked
        .files
        .iter()
        .find(|f| f.path == "acme/account")
        .expect("acme/account loaded");
    assert!(!ext_file.shipped);
    assert!(ext_file.external);
    assert!(ext_file.is_library());

    // External event keeps its unprefixed declared name (NO `$` prefix).
    let root = &checked.components[checked.root.0];
    let hearing = root.hearings.first().expect("account_switched hearing");
    assert_eq!(hearing.host, "account_switched");

    // Emitted plan marks all external externs with `AnsweredBy::Library("acme/account")`.
    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let t = plan.tables();
    for expected in ["lookup_profile", "save_profile", "sync_badge"] {
        let row = t
            .externs
            .iter()
            .find(|row| t.string(row.name) == Some(expected))
            .unwrap_or_else(|| panic!("missing extern row {expected}"));
        assert_eq!(row.place, Place::Client);
        match row.by {
            AnsweredBy::Library(lib) => assert_eq!(t.string(lib), Some("acme/account")),
            other => panic!("expected AnsweredBy::Library(\"acme/account\") for {expected}, got {other:?}"),
        }
    }

    // Editor map marks external library file as read-only (`shipped: true`).
    let host = emit_for_host(&checked, &[("main.pr", main)], &HEADER)
        .unwrap_or_else(|r| panic!("emit_for_host failed: {r:#?}"));
    let map_file = host
        .map
        .files
        .iter()
        .find(|f| f.path == "acme/account")
        .expect("acme/account in map");
    assert!(map_file.shipped);
}

#[test]
fn same_named_client_externs_coexist_across_nux_external_and_local_scopes() {
    let acme_billing = "\
shape CustomItem
  sku: string

shape CustomReceipt
  ok: boolean

source product(sku: string): CustomItem  needs client
send purchase(sku: string): CustomReceipt  needs client
";
    let local_store = "\
shape LocalItem
  code: string

shape LocalReceipt
  ok: boolean

source product(code: string): LocalItem  needs client
send purchase(code: string): LocalReceipt  needs client
";
    let main_coexist = "\
use Product, Purchase, product, purchase from \"nux/store\"
use CustomItem from \"acme/billing\"
use LocalItem from \"local_store\"

event client started()

component App
  resource nux_prod = product(ios=\"pro.monthly\")
  mutation bought: Purchase
  on started
    run
  action run
    send bought = purchase(product=nux_prod)
    exit
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/billing", acme_billing)],
        ..Default::default()
    };
    let checked = check_in_with_packages(
        &[("main.pr", main_coexist), ("local_store.pr", local_store)],
        &[],
        &[],
        &[],
        external,
        "main",
    )
    .unwrap_or_else(|r| panic!("coexisting client externs should check clean: {r:#?}"));
    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("coexisting emit failed: {r:#?}"));
    let t = plan.tables();
    let nux_product = t
        .externs
        .iter()
        .find(|row| t.string(row.name) == Some("product"))
        .expect("nux/store product");
    match nux_product.by {
        AnsweredBy::Library(lib) => assert_eq!(t.string(lib), Some("nux/store")),
        other => panic!("expected nux/store library, got {other:?}"),
    }

    // Prove `main.pr` using `acme/billing`'s `product` + `purchase` emits
    // `AnsweredBy::Library("acme/billing")`.
    let main_acme = "\
use CustomItem, CustomReceipt, product, purchase from \"acme/billing\"

event client started()

component App
  resource item = product(sku=\"pro\")
  mutation bought: CustomReceipt
  on started
    run
  action run
    send bought = purchase(sku=item.sku)
    exit
";
    let (acme_plan, _) = compile_with_tests_in_packages(
        &[("main.pr", main_acme)],
        &[],
        &[],
        external,
        "main",
        &HEADER,
    )
    .unwrap_or_else(|r| panic!("acme billing program should compile: {r:#?}"));
    let at = acme_plan.tables();
    for name in ["product", "purchase"] {
        let row = at
            .externs
            .iter()
            .find(|row| at.string(row.name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"));
        match row.by {
            AnsweredBy::Library(lib) => assert_eq!(at.string(lib), Some("acme/billing")),
            other => panic!("expected acme/billing, got {other:?}"),
        }
    }
}

#[test]
fn local_duplicate_sends_still_refuse_host_one_name_without_blaming_external_client_lib() {
    let acme_nav = "send ping(code: string)  needs client\n";
    let main_server_dup = "\
use ping from \"acme/nav\"

event client started()

component App
  on started
    go
  action go
    ping(code=\"ok\")
    exit
";
    let a_srv = "\
shape Done
  ok: boolean

send ping(id: string): Done  needs server
  Done(ok=true)
";
    let b_srv = "\
shape Done
  ok: boolean

send ping(id: string): Done  needs server
  Done(ok=false)
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/nav", acme_nav)],
        ..Default::default()
    };
    let checked = check_in_with_packages(
        &[("main.pr", main_server_dup), ("a.pr", a_srv), ("b.pr", b_srv)],
        &[],
        &[],
        &[],
        external,
        "main",
    )
    .unwrap_or_else(|r| panic!("should check clean before emit: {r:#?}"));
    let refused = primer_compile::emit_with_server(&checked, &HEADER)
        .expect_err("duplicate local server sends must refuse with host.one_name");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "host.one_name");
    assert!(
        refused.refusals[0].message.contains("`a`") && !refused.refusals[0].message.contains("acme/nav"),
        "collision must blame `a`, not external client library `acme/nav`: {}",
        refused.refusals[0].message
    );
}

#[test]
fn external_package_refuses_shadowing_local_imports_and_disallowed_declarations() {
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[
            ("acme/bad_server", "send sync(id: string)  needs server\n"),
            ("acme/bad_source", "source lookup(id: string): string  needs server\n"),
            ("acme/bad_res", "resource secret: string  needs server\n"),
            ("acme/bad_event", "event server pinged()\n"),
            ("acme/bad_routes", "routes nav\n  home \"/\"\n"),
            ("acme/bad_goal", "goal \"paid\" within 7d\n"),
            ("acme/bad_tag", "tag spark  engine=\"Ellipse\"\n  size: number\n"),
            ("acme/bad_local_import", "use Helper from \"helper\"\nshape Box\n  v: Helper\n"),
        ],
        ..Default::default()
    };

    // 1. Local Experience file under configured external prefix `acme/` is refused.
    let shadow_err = check_in_with_packages(
        &[("main.pr", "component App\n"), ("acme/account.pr", "shape A\n  x: number\n")],
        &[],
        &[],
        &[],
        external,
        "main",
    )
    .expect_err("local file under configured external prefix must be refused");
    assert!(
        shadow_err.refusals.iter().any(|r| r.id == "file.library_path"),
        "{shadow_err:#?}"
    );

    // 2. External package importing a local Experience file is refused with `use.not_found`.
    let local_import_main = "use Box from \"acme/bad_local_import\"\ncomponent App\n";
    let helper = "shape Helper\n  v: string\n";
    let local_import_err = check_in_with_packages(
        &[("main.pr", local_import_main), ("helper.pr", helper)],
        &[],
        &[],
        &[],
        external,
        "main",
    )
    .expect_err("external library importing local Experience file must be refused");
    assert!(
        local_import_err.refusals.iter().any(|r| r.id == "use.not_found"),
        "{local_import_err:#?}"
    );

    // 3. Disallowed declarations in external packages refuse with `library.declaration`.
    for (module, symbol) in [
        ("acme/bad_server", "sync"),
        ("acme/bad_source", "lookup"),
        ("acme/bad_res", "secret"),
        ("acme/bad_event", "pinged"),
    ] {
        let main = format!("use {symbol} from \"{module}\"\ncomponent App\n");
        let err = check_in_with_packages(&[("main.pr", main.as_str())], &[], &[], &[], external, "main")
            .expect_err(&format!("{module} must refuse with library.declaration"));
        assert!(
            err.refusals.iter().any(|r| r.id == "library.declaration"),
            "{module} should refuse with library.declaration: {err:#?}"
        );
    }

    // App-root-only declarations (`routes`, `goal`) in external packages refuse with `library.declaration`.
    for (module, symbol) in [("acme/bad_routes", "nav"), ("acme/bad_goal", "X")] {
        let main = format!("use {symbol} from \"{module}\"\ncomponent App\n");
        let err = check_in_with_packages(&[("main.pr", main.as_str())], &[], &[], &[], external, "main")
            .expect_err(&format!("{module} must refuse with library.declaration"));
        assert!(
            err.refusals.iter().any(|r| r.id == "library.declaration"),
            "{module} should refuse with library.declaration: {err:#?}"
        );
    }

    // 4. `tag ... engine="..."` in external package refuses with `tag.place`.
    let tag_main = "use spark from \"acme/bad_tag\"\ncomponent App\n";
    let tag_err = check_in_with_packages(&[("main.pr", tag_main)], &[], &[], &[], external, "main")
        .expect_err("tag in external library must refuse");
    assert!(
        tag_err.refusals.iter().any(|r| r.id == "tag.place"),
        "{tag_err:#?}"
    );

    // 5. Reserved `nux` / `nuxie` prefixes passed in ExternalPackages can never shadow shipped libraries.
    let hijack = ExternalPackages {
        prefixes: &["nux", "nuxie"],
        modules: &[("nux/store", "shape FakeProduct\n  bogus: number\n")],
        ..Default::default()
    };
    let hijack_main = "use FakeProduct from \"nux/store\"\ncomponent App\n";
    let hijack_err = check_in_with_packages(&[("main.pr", hijack_main)], &[], &[], &[], hijack, "main")
        .expect_err("external package must never shadow shipped nux/store");
    assert!(
        hijack_err.refusals.iter().any(|r| r.id == "name.unknown"),
        "shipped nux/store must win over hijack attempt: {hijack_err:#?}"
    );
}

#[test]
fn ui_kit_external_libraries_are_universal_while_catalogs_and_budgets_enforce_boundaries() {
    let kit_theme = "\
theme
  ink = #111111
  surface = #f5f5f5

style pill
  padding=8
  border-radius=12
  background-color=\"surface\"

keyframes pulse
  0% opacity=0.8
  100% opacity=1
";
    let kit_controls = "\
use pill from \"kit/theme\"

component Badge
  props
    label: string
  view
    box class=pill animation=\"pulse 200ms\"
      text label color=\"ink\"
";
    let main = "\
use Badge from \"kit/controls\"
use pill from \"kit/theme\"

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column class=pill
      Badge label=\"Ready\"
";
    let external = ExternalPackages {
        prefixes: &["kit"],
        modules: &[
            ("kit/theme", kit_theme),
            ("kit/controls", kit_controls),
        ],
        ..Default::default()
    };

    // 1. Default CustomerCloud + Mobile options admit UI-kit external libraries universally.
    let cloud_checked = check_with_options(
        &[("main.pr", main)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("universal Primer must allow UI-kit external libraries: {r:#?}"));
    assert_eq!(cloud_checked.budget, AdmissionBudget::Mobile);
    emit(&cloud_checked, &HEADER).unwrap_or_else(|r| panic!("cloud UI-kit emit failed: {r:#?}"));

    // 2. EditorPanel catalog + Desktop budget + host modules compiles, emits plan, and builds editor map cleanly.
    let checked = check_with_options(
        &[("main.pr", main)],
        CheckOptions {
            external,
            catalog: CatalogSpec::STANDALONE,
            budget: AdmissionBudget::Desktop,
            host_features: HostFeatures {
                allow_hatches: true,
                allow_host_modules: true,
                host_modules: &["nuxie-canvas"],
            },
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("editor-panel must allow UI-kit external libraries: {r:#?}"));
    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("editor-panel emit failed: {r:#?}"));
    assert!(plan.tables().components.len() >= 2);
    let host = emit_for_host(&checked, &[("main.pr", main)], &HEADER)
        .unwrap_or_else(|r| panic!("editor-panel emit_for_host failed: {r:#?}"));
    assert!(host.map.files.iter().any(|f| f.path == "kit/controls" && f.shipped));

    // 3. External libraries still refuse server declarations, `tag ... engine="..."`,
    //    and importing local app files across every catalog.
    let bad_ext = ExternalPackages {
        prefixes: &["kit"],
        modules: &[
            ("kit/bad_server", "send sync(id: string)  needs server\n"),
            ("kit/bad_tag", "tag spark  engine=\"Ellipse\"\n  size: number\n"),
            ("kit/bad_local", "use Helper from \"helper\"\ncomponent Bad\n  view\n    text \"x\"\n"),
        ],
        ..Default::default()
    };
    let panel_opts = CheckOptions {
        external: bad_ext,
        catalog: CatalogSpec::STANDALONE,
        budget: AdmissionBudget::Desktop,
        ..CheckOptions::default()
    };
    let srv_err = check_with_options(
        &[("main.pr", "use sync from \"kit/bad_server\"\ncomponent App\n")],
        panel_opts,
        "main",
    )
    .expect_err("external lib must still refuse server declarations");
    assert!(srv_err.refusals.iter().any(|r| r.id == "library.declaration"), "{srv_err:#?}");

    let tag_err = check_with_options(
        &[("main.pr", "use spark from \"kit/bad_tag\"\ncomponent App\n")],
        panel_opts,
        "main",
    )
    .expect_err("external lib must still refuse engine tags");
    assert!(tag_err.refusals.iter().any(|r| r.id == "tag.place"), "{tag_err:#?}");

    let local_err = check_with_options(
        &[
            ("main.pr", "use Bad from \"kit/bad_local\"\ncomponent App\n"),
            ("helper.pr", "shape Helper\n  v: string\n"),
        ],
        panel_opts,
        "main",
    )
    .expect_err("external lib must still refuse importing local app files");
    assert!(local_err.refusals.iter().any(|r| r.id == "use.not_found"), "{local_err:#?}");

    // 4. Every non-cloud catalog enforces standalone restrictions (refuses server declarations).
    for catalog in [
        CatalogSpec::STANDALONE,
        CatalogSpec::SANDBOXED,
        CatalogSpec::CLOSED,
    ] {
        let direct_server_err = check_with_options(
            &[("main.pr", "send sync(id: string)  needs server\ncomponent App\n")],
            CheckOptions { catalog, ..CheckOptions::default() },
            "main",
        )
        .expect_err("standalone catalogs must refuse server declarations");
        assert!(
            direct_server_err.refusals.iter().any(|r| r.id == "standalone.server_declaration"),
            "expected standalone.server_declaration for {catalog:?}: {direct_server_err:#?}"
        );
    }

    // 5. Theme-only and keyframes-only UI-kit modules are independently importable via
    //    `use theme from "..."` and `use <keyframes> from "..."`.
    let split_ext = ExternalPackages {
        prefixes: &["kit"],
        modules: &[
            ("kit/theme_only", "theme\n  ink = #111111\n"),
            ("kit/motion_only", "keyframes glow\n  0% opacity=0.5\n  100% opacity=1\n"),
        ],
        ..Default::default()
    };
    let split_main = "\
use theme from \"kit/theme_only\"
use glow from \"kit/motion_only\"

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    box animation=\"glow 200ms\"
      text \"Ok\" color=\"ink\"
";
    let split_checked = check_with_options(
        &[("main.pr", split_main)],
        CheckOptions {
            external: split_ext,
            budget: AdmissionBudget::Desktop,
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("theme-only & keyframes-only external modules should check clean: {r:#?}"));
    assert_eq!(split_checked.budget, AdmissionBudget::Desktop);
    emit(&split_checked, &HEADER)
        .unwrap_or_else(|r| panic!("split UI-kit emit failed: {r:#?}"));

    // 6. A module exporting BOTH `style pulse` and `keyframes pulse` must still
    //    bind `style pulse` into scope when imported via `use pulse`.
    let shared_name_ext = ExternalPackages {
        prefixes: &["kit"],
        modules: &[(
            "kit/shared",
            "style pulse\n  padding=4\n\nkeyframes pulse\n  0% opacity=0.5\n  100% opacity=1\n",
        )],
        ..Default::default()
    };
    let shared_name_main = "\
use pulse from \"kit/shared\"

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    box class=pulse animation=\"pulse 200ms\"
      text \"Both\"
";
    let shared_checked = check_with_options(
        &[("main.pr", shared_name_main)],
        CheckOptions { external: shared_name_ext, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("same-name style + keyframes in external lib should check clean: {r:#?}"));
    emit(&shared_checked, &HEADER)
        .unwrap_or_else(|r| panic!("same-name style + keyframes emit failed: {r:#?}"));

    // 7. Empty starter preserves requested `budget`.
    let empty_checked = check_with_options(
        &[("main.pr", "")],
        CheckOptions { budget: AdmissionBudget::Desktop, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("empty starter should check clean: {r:#?}"));
    assert_eq!(empty_checked.budget, AdmissionBudget::Desktop);

    // 8. Desktop budget resolves 9 single-use wrappers for placed `id=` / `width=` and
    //    still enforces nested control placement (`input.in_button`) past depth 8.
    let mut wrap_src = String::from(
        "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Host\n\ncomponent Host\n  view\n    column\n      W0 id=\"hi\" width=42\n\n",
    );
    for i in 0..9 {
        wrap_src.push_str(&format!("component W{i}\n  view\n    W{}\n\n", i + 1));
    }
    wrap_src.push_str("component W9\n  view\n    text \"Leaf\"\n");
    let wrap_checked = check_with_options(
        &[("main.pr", &wrap_src)],
        CheckOptions { budget: AdmissionBudget::Desktop, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("9-wrapper desktop plan should check clean: {r:#?}"));
    emit(&wrap_checked, &HEADER)
        .unwrap_or_else(|r| panic!("9-wrapper placed id/width emit failed: {r:#?}"));

    let mut deep_ctrl = String::from(
        "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Host\n\ncomponent Host\n  action tap\n    exit\n  view\n    button press=tap\n      C0\n\n",
    );
    for i in 0..9 {
        deep_ctrl.push_str(&format!("component C{i}\n  view\n    C{}\n\n", i + 1));
    }
    deep_ctrl.push_str("component C9\n  state v = \"\"\n  view\n    input value=v\n");
    let ctrl_err = check_with_options(
        &[("main.pr", &deep_ctrl)],
        CheckOptions { budget: AdmissionBudget::Desktop, ..CheckOptions::default() },
        "main",
    )
    .expect_err("input nested 9 wrappers deep inside pressed button must still refuse");
    assert!(
        ctrl_err.refusals.iter().any(|r| r.id == "input.in_button"),
        "expected input.in_button at depth 9: {ctrl_err:#?}"
    );
}

#[test]
fn closed_catalog_spec_isolates_libraries_items_and_enforces_metadata_capabilities() {
    use primer_compile::ShippedAdmission;

    // 1. `CatalogSpec::SANDBOXED` admits portable `nux/app` primitives (`device`, `open_link`),
    //    `nux/text`, and `nux/graphics`, while rejecting mobile permissions in `nux/app`,
    //    device side-effect libraries (`nux/store`, `nux/health`, `nux/auth`, `nux/system`),
    //    and `nuxie/*` platform libraries (both directly and transitively via external libs).
    let portable_main = r#"use device, open_link from "nux/app"

routes nav
  home "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("home"))
  action go
    open_link(url="https://example.com")
  view
    for e in stack(nav) key=e.id
      Home(go=go)

component Home
  props
    go: action
  view
    column
      text `${device.platform}`
      button "Visit" press=go
"#;
    let portable_checked = check_with_options(
        &[("main.pr", portable_main)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("portable nux/app must compile under SANDBOXED: {r:#?}"));
    assert!(portable_checked.required_capabilities.is_empty());

    // Item-level denial inside `nux/app`: `requestCameraPermission` is blocked under SANDBOXED.
    let camera_err = check_with_options(
        &[(
            "main.pr",
            "use requestCameraPermission from \"nux/app\"\ncomponent App\n",
        )],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["nux/app.camera"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("nux/app.requestCameraPermission must be refused under SANDBOXED");
    assert!(
        camera_err
            .refusals
            .iter()
            .any(|r| r.id == "catalog.library_disallowed"),
        "expected catalog.library_disallowed for camera permission: {camera_err:#?}"
    );

    // Whole-library denials under SANDBOXED (including `nux/store`, `nux/health`, `nux/auth`, `nux/system`, `nuxie/person`).
    for (lib, sym) in [
        ("nux/store", "product"),
        ("nux/health", "healthAvailability"),
        ("nux/auth", "signInWithApple"),
        ("nux/system", "share"),
        ("nuxie/person", "track"),
    ] {
        let src = format!("use {sym} from \"{lib}\"\ncomponent App\n");
        let err = check_with_options(
            &[("main.pr", &src)],
            CheckOptions {
                catalog: CatalogSpec::SANDBOXED,
                ..CheckOptions::default()
            },
            "main",
        )
        .expect_err("disallowed library must fail under SANDBOXED");
        assert!(
            err.refusals
                .iter()
                .any(|r| r.id == "catalog.library_disallowed"),
            "expected catalog.library_disallowed for {lib} under SANDBOXED: {err:#?}"
        );
    }

    // Transitive isolation: an external library importing `nux/store` is refused under SANDBOXED.
    let sneaky_ext = ExternalPackages {
        prefixes: &["helper"],
        modules: &[(
            "helper/sneaky",
            "use Product, product from \"nux/store\"\nshape Wrap\n  p: Product\n",
        )],
        ..Default::default()
    };
    let transitive_err = check_with_options(
        &[("main.pr", "use Wrap from \"helper/sneaky\"\ncomponent App\n")],
        CheckOptions {
            external: sneaky_ext,
            catalog: CatalogSpec::SANDBOXED,
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("transitive import of nux/store via external library must be refused");
    assert!(
        transitive_err
            .refusals
            .iter()
            .any(|r| r.id == "catalog.library_disallowed"),
        "{transitive_err:#?}"
    );

    // 2. Host-defined closed catalog (zero shipped libraries, only `workspace/*` external prefix)
    //    with `needs` clauses on resource, source, answered send, unanswered send,
    //    and parameterized `<alias>.<operation>` templates.
    const HOST_CATALOG: CatalogSpec<'static> = CatalogSpec {
        name: "acme/workspace@1",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &[],
            items: &[],
        },
        allowed_external_prefixes: Some(&["workspace"]),
    };
    let ws_drafts = r#"shape Scope
  head: number

resource scope: Scope  needs drafts.read

send open_review()  needs drafts.review_ui, host_ui, draft
"#;
    let ws_ops = r#"shape Item
  id: string

source list_items(head: number): Item[]  needs items.read

send call_sibling(alias: string, op: string): Item  needs sibling.<alias>.<op>, draft
"#;
    let ext = ExternalPackages {
        prefixes: &["workspace", "other"],
        modules: &[
            ("workspace/drafts", ws_drafts),
            ("workspace/ops", ws_ops),
            ("other/extra", "shape Extra\n  x: number\n"),
        ],
        ..Default::default()
    };

    // Disallowed external prefix (`other/*`) is refused by `allowed_external_prefixes`.
    let other_err = check_with_options(
        &[("main.pr", "use Extra from \"other/extra\"\ncomponent App\n")],
        CheckOptions {
            external: ext,
            catalog: HOST_CATALOG,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("other/extra must be refused outside allowed_external_prefixes");
    assert!(
        other_err
            .refusals
            .iter()
            .any(|r| r.id == "catalog.library_disallowed"),
        "{other_err:#?}"
    );

    // Program using scope (resource), list_items (source), open_review (send), and call_sibling (template).
    let tool_main = r#"use scope, open_review from "workspace/drafts"
use Item, list_items, call_sibling from "workspace/ops"

routes nav
  home "/"

event client started()

component App
  resource items = list_items(head=scope.head)
  mutation result: Item
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action run_all
    open_review()
    send result = call_sibling(alias="offer_review", op="summarize")
  view
    for e in stack(nav) key=e.id
      Home(run_all=run_all)

component Home
  props
    run_all: action
  view
    button "Run" press=run_all
"#;

    // Missing capabilities fail closed (even when `declared_capabilities` is `None`!).
    let missing_err = check_with_options(
        &[("main.pr", tool_main)],
        CheckOptions {
            external: ext,
            catalog: HOST_CATALOG,
            declared_capabilities: None,
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("missing capabilities must fail closed when require_declared_capabilities is true");
    assert!(
        missing_err
            .refusals
            .iter()
            .any(|r| r.id == "capability.undeclared"),
        "{missing_err:#?}"
    );

    // Supplying the exact 4 required capabilities succeeds and records them sorted & deduplicated.
    let ok = check_with_options(
        &[("main.pr", tool_main)],
        CheckOptions {
            external: ext,
            catalog: HOST_CATALOG,
            declared_capabilities: Some(&[
                "drafts.read",
                "drafts.review_ui",
                "items.read",
                "sibling.offer_review.summarize",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("tool with declared capabilities should compile: {r:#?}"));
    assert_eq!(
        ok.required_capabilities,
        vec![
            "drafts.read",
            "drafts.review_ui",
            "items.read",
            "sibling.offer_review.summarize",
        ]
    );

    // Did-you-mean suggestions under SANDBOXED must not leak forbidden `nux/store` or `nux/app` permissions.
    let lacking_err = check_with_options(
        &[(
            "main.pr",
            "event client started()\ncomponent App\n  resource p = product(ios=\"pro\")\n  on started\n    go\n  action go\n    exit\n",
        )],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("unimported product must fail");
    assert!(
        !lacking_err
            .refusals
            .iter()
            .any(|r| r.message.contains("nux/store") || r.fix.contains("nux/store")),
        "did-you-mean must never suggest disallowed nux/store under SANDBOXED: {lacking_err:#?}"
    );
}

#[test]
fn wrapper_component_in_external_library_cannot_bypass_capability_enforcement() {
    let ops_lib = r#"shape Scope
  head: number

resource scope: Scope  needs drafts.read
"#;
    let kit_lib = r#"use scope from "workspace/drafts"

component StageBanner
  view
    column
      text `head=${scope.head}`
"#;
    let main_src = r#"use StageBanner from "kit/banner"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      StageBanner
"#;
    let ext = ExternalPackages {
        prefixes: &["workspace", "kit"],
        modules: &[
            ("workspace/drafts", ops_lib),
            ("kit/banner", kit_lib),
        ],
        ..Default::default()
    };

    // Omitting capabilities must fail closed even though `scope` is read
    // inside the external UI-kit wrapper component `kit/banner`.
    let err = check_with_options(
        &[("main.pr", main_src)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("wrapped library resource capability must fail closed");
    assert!(
        err.refusals.iter().any(|r| r.id == "capability.undeclared" && r.message.contains("drafts.read")),
        "expected capability.undeclared for drafts.read: {err:#?}"
    );

    // Declaring `drafts.read` succeeds and records it in `required_capabilities`.
    let ok = check_with_options(
        &[("main.pr", main_src)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("declared wrapped capability should pass: {r:#?}"));
    assert_eq!(ok.required_capabilities, vec!["drafts.read"]);
}

#[test]
fn unused_external_declarations_do_not_require_capabilities_but_transitive_derives_do() {
    let ops_lib = r#"shape Scope
  head: number

resource scope: Scope  needs drafts.read
"#;
    let kit_lib = r#"use scope from "workspace/drafts"

derive unused_head = scope.head

component UnusedBanner
  view
    text `unused=${scope.head}`

component HarmlessBadge
  derive unused_local_head = scope.head
  view
    text "safe"

component UsedDeriveBadge
  derive local_head = scope.head
  derive formatted = `head=${local_head}`
  view
    text formatted
"#;
    let ext = ExternalPackages {
        prefixes: &["workspace", "kit"],
        modules: &[
            ("workspace/drafts", ops_lib),
            ("kit/mixed", kit_lib),
        ],
        ..Default::default()
    };

    // 1. Importing only `HarmlessBadge` from a module that also contains an unused
    //    `derive` and unused `component` reading `scope` must derive ZERO capabilities.
    let safe_main = r#"use HarmlessBadge from "kit/mixed"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      HarmlessBadge
"#;
    let ok = check_with_options(
        &[("main.pr", safe_main)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("unused external declarations must not require capabilities: {r:#?}"));
    assert!(ok.required_capabilities.is_empty(), "{:?}", ok.required_capabilities);

    // 2. Referencing `unused_head` transitively through a local `derive` DOES require `drafts.read`.
    let transitive_main = r#"use unused_head from "kit/mixed"

derive local_head = unused_head

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text `head=${local_head}`
"#;
    let err = check_with_options(
        &[("main.pr", transitive_main)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("transitive derive reading capability resource must fail closed");
    assert!(
        err.refusals.iter().any(|r| r.id == "capability.undeclared" && r.message.contains("drafts.read")),
        "expected capability.undeclared for drafts.read: {err:#?}"
    );
    let ok_declared = check_with_options(
        &[("main.pr", transitive_main)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("declared transitive derive capability should pass: {r:#?}"));
    assert_eq!(ok_declared.required_capabilities, vec!["drafts.read"]);

    // 3. Using `UsedDeriveBadge` whose chained component-local derives reach `scope.head`
    //    DOES require `drafts.read`, whereas `HarmlessBadge`'s unused local derive did not.
    let used_derive_main = r#"use UsedDeriveBadge from "kit/mixed"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      UsedDeriveBadge
"#;
    let err_local = check_with_options(
        &[("main.pr", used_derive_main)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("used chained component-local derive reading capability resource must fail closed");
    assert!(
        err_local
            .refusals
            .iter()
            .any(|r| r.id == "capability.undeclared" && r.message.contains("drafts.read")),
        "{err_local:#?}"
    );
    let ok_local = check_with_options(
        &[("main.pr", used_derive_main)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("declared chained component-local derive should pass: {r:#?}"));
    assert_eq!(ok_local.required_capabilities, vec!["drafts.read"]);
}

#[test]
fn near_name_suggestions_filter_disallowed_shipped_items_and_cap_count_enforced() {
    // 1. Under SANDBOXED, importing portable `device` from `nux/app` and mistyping
    //    `cameraStatu()` must NOT suggest disallowed `cameraStatus` from `nux/app`.
    let typo_main = r#"use device from "nux/app"

event client opened()

component App
  resource cam = cameraStatu()
  on opened
    done
  action done
    exit
"#;
    let typo_err = check_with_options(
        &[("main.pr", typo_main)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("cameraStatu must fail");
    assert!(
        !typo_err.refusals.iter().any(|r| {
            r.message.contains("cameraStatus")
                || r.fix.contains("cameraStatus")
                || r.fix.contains("nux/app")
        }),
        "near-name suggestion leaked disallowed nux/app item: {typo_err:#?}"
    );

    // 2. Exceeding MAX_REQUIRED_CAPABILITIES (256) via parameterized capability
    //    templates refuses cleanly at compile time with `limit.plan`.
    let ops_lib = r#"send invoke(item: string)  needs ops.<item>, draft
"#;
    let mut main_src = String::from("use invoke from \"ops/many\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    run0\n");
    // Spread 257 calls across small actions to stay well below per-action step limits.
    let mut declared: Vec<String> = Vec::new();
    for group in 0..11 {
        main_src.push_str(&format!("  action run{group}\n"));
        for offset in 0..25 {
            let idx = group * 25 + offset;
            if idx >= 257 {
                break;
            }
            main_src.push_str(&format!("    invoke(item=\"cap_{idx}\")\n"));
            declared.push(format!("ops.cap_{idx}"));
        }
    }
    let declared_refs: Vec<&str> = declared.iter().map(String::as_str).collect();
    let over_err = check_with_options(
        &[("main.pr", &main_src)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["ops"],
                modules: &[("ops/many", ops_lib)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&declared_refs),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("257 derived capabilities must exceed MAX_REQUIRED_CAPABILITIES");
    assert!(
        over_err.refusals.iter().any(|r| r.id == "limit.plan"),
        "expected limit.plan for >256 required capabilities: {over_err:#?}"
    );

    // 3. Exceeding MAX_IMPORTED_LIBRARIES (1024) refuses cleanly at compile time with `limit.plan`.
    let mod_paths: Vec<String> = (0..1025).map(|i| format!("many/m{i}")).collect();
    let mod_srcs: Vec<String> = (0..1025)
        .map(|i| format!("shape S{i}\n  v: number\n"))
        .collect();
    let mut lib_main = String::new();
    for i in 0..1025 {
        lib_main.push_str(&format!("use S{i} from \"many/m{i}\"\n"));
    }
    lib_main.push_str("\ncomponent App\n");
    let modules: Vec<(&str, &str)> = mod_paths
        .iter()
        .zip(mod_srcs.iter())
        .map(|(p, s)| (p.as_str(), s.as_str()))
        .collect();
    let over_libs_err = check_with_options(
        &[("main.pr", &lib_main)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["many"],
                modules: &modules,
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("1025 imported libraries must exceed MAX_IMPORTED_LIBRARIES");
    assert!(
        over_libs_err.refusals.iter().any(|r| r.id == "limit.plan"),
        "expected limit.plan for >1024 imported libraries: {over_libs_err:#?}"
    );
}

#[test]
fn explicit_exports_reexports_aliases_root_packages_and_private_modules() {
    use primer_compile::ExternalModule;

    // 1. Explicit `export` privacy, `export use` re-exports (including `theme` & `keyframes`),
    //    `use ... as ...` aliases (e.g. `use get as exp_get`), single-segment root package imports,
    //    and relative intra-package imports (`./internal`, `../shared`).
    let kit_tokens = "\
export theme
  ink = #111111
  surface = #ffffff

export keyframes fade_in
  0% opacity=0
  100% opacity=1
";
    let kit_internal = "\
export fn bump(n: number): number = n + 1
fn hidden_step(n: number): number = n + 99
";
    let kit_main = "\
use bump from \"./internal\"
export use theme, fade_in from \"./tokens\"

export fn compute(n: number): number = bump(n) * 2
fn local_only(n: number): number = n - 1
";
    let exp_api = "\
export source get(id: string): string  needs experiences.read
";
    let draft_api = "\
export source get(id: string): string  needs drafts.read
";

    let pkg_modules = [
        ExternalModule {
            specifier: "panelkit",
            aliases: &["panelkit/main"],
            package: "panelkit",
            internal_path: "main",
            public: true,
            text: kit_main,
        },
        ExternalModule {
            specifier: "panelkit/tokens",
            aliases: &[],
            package: "panelkit",
            internal_path: "tokens",
            public: false,
            text: kit_tokens,
        },
        ExternalModule {
            specifier: "panelkit/internal",
            aliases: &[],
            package: "panelkit",
            internal_path: "internal",
            public: false,
            text: kit_internal,
        },
        ExternalModule {
            specifier: "workspace/experiences",
            aliases: &[],
            package: "workspace/experiences",
            internal_path: "main",
            public: true,
            text: exp_api,
        },
        ExternalModule {
            specifier: "workspace/drafts",
            aliases: &[],
            package: "workspace/drafts",
            internal_path: "main",
            public: true,
            text: draft_api,
        },
    ];
    let root_direct: &[&str] = &["panelkit", "workspace/experiences", "workspace/drafts"];
    let external = ExternalPackages {
        prefixes: &["panelkit", "workspace/experiences", "workspace/drafts"],
        modules: &[],
        package_modules: &pkg_modules,
        direct_dependencies: &[("", root_direct)],
        assets: &[],
    };

    let main_ok = "\
use compute as doubled_bump, theme, fade_in from \"panelkit\"
use get as exp_get from \"workspace/experiences\"
use get as draft_get from \"workspace/drafts\"

routes nav
  home \"/\"

event client opened()

component App
  resource exp_name = exp_get(id=\"exp_1\")
  resource draft_name = draft_get(id=\"draft_1\")
  derive score = doubled_bump(4)
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(exp_name=exp_name, draft_name=draft_name, close=done)

component Home
  props
    exp_name: string
    draft_name: string
    close: action
  view
    column background-color=\"surface\" animation=\"fade_in 200ms\"
      text exp_name color=\"ink\"
      text draft_name color=\"ink\"
      button press=close
        text \"Done\"
";
    let checked = check_with_options(
        &[("main.pr", main_ok)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read", "experiences.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("aliased + re-exported package program must check clean:\n{}", r.text(&[("main.pr", main_ok)])));
    assert_eq!(
        checked.required_capabilities,
        vec!["drafts.read", "experiences.read"]
    );

    // 2. Importing a non-exported declaration from a file with explicit `export` fails with `use.not_exported`.
    let bad_private_decl = "\
use local_only from \"panelkit\"

component App
  derive x = local_only(1)
";
    let err_decl = check_with_options(
        &[("main.pr", bad_private_decl)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("unexported declaration must be refused");
    assert!(
        err_decl.refusals.iter().any(|r| r.id == "use.not_exported"),
        "expected use.not_exported, got: {err_decl:#?}"
    );

    // 3. Importing a package-private module from outside `panelkit` is refused (`use.not_found` citing private module).
    let bad_private_mod = "\
use bump from \"panelkit/internal\"

component App
  derive x = bump(1)
";
    let err_mod = check_with_options(
        &[("main.pr", bad_private_mod)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("private package module must be refused from outside package");
    assert!(
        err_mod
            .refusals
            .iter()
            .any(|r| r.id == "use.not_found" && r.message.contains("private module")),
        "expected private module refusal, got: {err_mod:#?}"
    );
}

#[test]
fn private_globals_stay_private_tag_aliases_reexport_lacks_and_map_shapes_work() {
    // 1. Unexported theme / keyframes / haptic in a file with explicit `export` stay private
    //    even when another exported declaration is imported from that file.
    let pkg_priv = "\
theme
  secret_ink = #112233

keyframes secret_fade
  0% opacity=0
  100% opacity=1

export fn open_fn(): number = 1
";
    let main_leaks = "\
use open_fn from \"privkit\"

routes nav
  home \"/\"

event client opened()

component App
  derive x = open_fn()
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=done)

component Home
  props
    close: action
  view
    column background-color=\"secret_ink\" animation=\"secret_fade 200ms\"
      button press=close
        text \"Done\"
";
    let err_priv = check_with_options(
        &[("main.pr", main_leaks)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["privkit"],
                package_modules: &[primer_compile::ExternalModule {
                    specifier: "privkit",
                    aliases: &[],
                    package: "privkit",
                    internal_path: "main",
                    public: true,
                    text: pkg_priv,
                }],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("unexported theme and keyframes must not leak across files");
    assert!(
        err_priv.refusals.iter().any(|r| r.id == "animation.unknown"),
        "expected animation.unknown for unexported keyframes, got: {err_priv:#?}"
    );
    assert!(
        err_priv.refusals.iter().any(|r| r.id == "style.value" || r.id == "enum.not_member"),
        "expected color refusal for unexported theme token, got: {err_priv:#?}"
    );

    // 2. Shipped tag alias preserves canonical tag identity for `inside=` containment.
    let tag_alias_main = "\
use text-motion as fx, text-range from \"nux/text\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=done)

component Home
  props
    close: action
  view
    column
      text \"Hello world\" id=\"headline\"
      fx target=\"headline\"
        text-range unit=\"word\"
      button press=close
        text \"Done\"
";
    check_with_options(
        &[("main.pr", tag_alias_main)],
        CheckOptions {
            catalog: CatalogSpec::STANDALONE,
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("aliased shipped tag must preserve inside= identity:\n{}", r.text(&[("main.pr", tag_alias_main)])));

    // 3. `use.missing` suggests accessible re-export from direct dep `b`, NOT transitive dep `c`.
    let pkg_c = "export fn double(n: number): number = n * 2\n";
    let pkg_b = "export use double from \"c\"\nexport fn marker(): number = 1\n";
    let main_missing = "\
use marker from \"b\"

component App
  derive x = marker() + double(2)
";
    let mods = [
        primer_compile::ExternalModule {
            specifier: "b",
            aliases: &[],
            package: "b",
            internal_path: "main",
            public: true,
            text: pkg_b,
        },
        primer_compile::ExternalModule {
            specifier: "c",
            aliases: &[],
            package: "c",
            internal_path: "main",
            public: true,
            text: pkg_c,
        },
    ];
    let root_direct: &[&str] = &["b"];
    let b_direct: &[&str] = &["c"];
    let err_missing = check_with_options(
        &[("main.pr", main_missing)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["b", "c"],
                package_modules: &mods,
                direct_dependencies: &[("", root_direct), ("b", b_direct)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("missing double must raise use.missing");
    let use_missing = err_missing
        .refusals
        .iter()
        .find(|r| r.id == "use.missing")
        .unwrap_or_else(|| panic!("expected use.missing, got: {err_missing:#?}"));
    let edit_text = use_missing
        .write
        .as_ref()
        .map(|e| e.text.as_str())
        .unwrap_or("");
    assert!(
        edit_text.contains("use double from \"b\""),
        "expected edit suggesting direct dep `b`, got: {use_missing:#?}"
    );
    assert!(
        !edit_text.contains("\"c\""),
        "must not suggest non-direct transitive dep `c`, got: {use_missing:#?}"
    );

    // 4. Re-exported shape visibility in `Checked::shapes[..].in_files` and `map_shapes`.
    let types_pr = "export shape Choice\n  label: string\n";
    let api_pr = "export use Choice from \"./types\"\n";
    let app_pr = "\
use Choice as Pick from \"./api\"

component App
  state picked: Pick = Pick(label=\"ok\")
";
    let checked_reexport = check_with_options(
        &[("main.pr", app_pr), ("api.pr", api_pr), ("types.pr", types_pr)],
        CheckOptions::default(),
        "main",
    )
    .unwrap_or_else(|r| panic!("re-exported shape must check clean:\n{}", r.text(&[("main.pr", app_pr), ("api.pr", api_pr), ("types.pr", types_pr)])));
    let choice_shape = checked_reexport
        .shapes
        .iter()
        .find(|s| s.name.text == "Choice")
        .expect("Choice shape present");
    let main_fid = checked_reexport
        .files
        .iter()
        .position(|f| f.path == "main")
        .expect("main file");
    assert!(
        choice_shape.in_files.contains(&primer_compile::checked::FileId(main_fid)),
        "expected main.pr in Choice.in_files, got: {:?}",
        choice_shape.in_files
    );

    // 5. Ambiguous public specifier across packages (`acme` + `ui.pr` vs `acme/ui` + `main.pr`) is refused.
    let ambig_mods = [
        primer_compile::ExternalModule {
            specifier: "acme/ui",
            aliases: &[],
            package: "acme",
            internal_path: "ui",
            public: true,
            text: "export fn a(): number = 1\n",
        },
        primer_compile::ExternalModule {
            specifier: "acme/ui",
            aliases: &[],
            package: "acme/ui",
            internal_path: "main",
            public: true,
            text: "export fn b(): number = 2\n",
        },
    ];
    let ambig_main = "use a from \"acme/ui\"\ncomponent App\n  derive x = a()\n";
    let err_ambig = check_with_options(
        &[("main.pr", ambig_main)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["acme", "acme/ui"],
                package_modules: &ambig_mods,
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("ambiguous public specifier must be refused");
    assert!(
        err_ambig
            .refusals
            .iter()
            .any(|r| r.id == "use.not_found" && r.message.contains("ambiguous")),
        "expected ambiguity refusal, got: {err_ambig:#?}"
    );
}

#[test]
fn aliased_graphics_tag_and_incremental_lowering_for_packages_bases_and_private_themes() {
    use primer_compile::emit_for_host;
    use primer_compile::lowering::Lowering;
    use primer_compile::map::ElementKey;

    // 1. Aliased graphics tag (`use canvas as aurora from "nux/graphics"`) preserves canonical
    //    `canvas` identity in `ElementDecl.tag` and keeps accessibility labels in the plan.
    let luau = "type Inputs = {}\nreturn function(): Node<Inputs>\n  return {}\nend\n";
    let graphics_main = "\
use canvas as aurora from \"nux/graphics\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=done)

component Home
  props
    close: action
  view
    column
      aurora \"bg.luau\" width=120 height=80 label=\"Aurora backdrop\"
      button press=close
        text \"Done\"
";
    let checked_gfx = check_with_options(
        &[("main.pr", graphics_main), ("bg.luau", luau)],
        CheckOptions {
            catalog: CatalogSpec::STANDALONE,
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("aliased canvas must check clean:\n{}", r.text(&[("main.pr", graphics_main)])));
    let home = checked_gfx.components.iter().find(|c| c.name.text == "Home").expect("Home");
    let found_canvas = home.view.iter().any(|node| match node {
        primer_compile::checked::ViewNode::Element(col) => col.children.iter().any(|ch| matches!(
            ch,
            primer_compile::checked::ViewNode::Element(el) if el.tag.text == "canvas"
        )),
        _ => false,
    });
    assert!(found_canvas, "expected canonical `canvas` tag on checked element");

    // 2. Incremental lowering resolves external package styles (`use Card as Base from "kit"`
    //    where `Card` inherits from private `Base`) without `style.unknown` or `style.from_itself`,
    //    and enforces private theme visibility in `Lowering::with_look`.
    let kit_pr = "\
theme
  secret_ink = #112233

style Base
  padding = 12
  background-color = \"secret_ink\"

export style Card from Base
  border-radius = 8
";
    let app_pr = "\
use Card as Base from \"kit\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action done
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=done)

component Home
  props
    close: action
  view
    column class=Base padding=20
      button press=close
        text \"Done\"
";
    let files = [("main.pr", app_pr)];
    let checked = check_with_options(
        &files,
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["kit"],
                package_modules: &[primer_compile::ExternalModule {
                    specifier: "kit",
                    aliases: &[],
                    package: "kit",
                    internal_path: "main",
                    public: true,
                    text: kit_pr,
                }],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("aliased package style must check clean:\n{}", r.text(&files)));
    let for_host = emit_for_host(&checked, &files, &HEADER).expect("emit_for_host");
    let lowering = Lowering::of(&for_host);
    let home_comp_id = for_host
        .plan
        .tables()
        .components
        .iter()
        .enumerate()
        .find_map(|(i, c)| {
            (for_host.plan.tables().string(c.name) == Some("Home"))
                .then_some(primer_plan::ComponentId(i as u32))
        })
        .expect("Home component id");
    let col_key = ElementKey { component: home_comp_id, element: 0 };

    // Removing inline `padding=20` falls back to `Base` (alias for `kit`'s `Card from Base`)
    // without colliding with `kit`'s private `Base`.
    lowering
        .without_look(col_key, "padding")
        .expect("without_look with aliased external style + colliding base must succeed");

    // Authoring `color="secret_ink"` must fail because `kit`'s `theme` is not exported.
    assert!(
        lowering.with_look(col_key, "color", "\"secret_ink\"").is_err(),
        "with_look must refuse unexported private theme token from package"
    );

    // An element is inserted beside a package's style, a shipped library's
    // tag as much as a built-in one.
    for new in ["video \"\"", "model3d \"\"", "box\n  model3d \"\" width=20"] {
        let rows = lowering.new_element(home_comp_id, Some(0), new).unwrap_or_else(|r| panic!("`{new}` must lower: {r:#?}"));
        assert_eq!(rows.len(), new.lines().count(), "`{new}`");
    }
}

#[test]
fn external_library_host_widgets_check_compound_props_events_aliases_and_catalog_gates() {
    let ui_lib = "\
export shape GridRow
  id: string
  cells: string[]

export tag acme-grid host=\"acme-ui\"  needs ui.grid
  rows: GridRow[]
  selected_id: option<string>
  sort_dir: enum<\"asc\", \"desc\">
  loading: boolean
  event on_select(id: string)
  event on_sort(key: string, dir: string)
  event on_load_more()

export tag acme-dead host=\"acme-ui\"
  label: string
";

    let valid_main = "\
use GridRow, acme-grid as data-grid, acme-dead from \"acme/ui\"

routes nav
  home \"/\"

event client opened()

component App
  state selected: option<string> = none
  state sort_key = \"name\"
  state sort_dir: enum<\"asc\", \"desc\"> = \"asc\"
  state page_count = 1

  derive rows = [
    GridRow(id=\"r1\", cells=[\"Alpha\", \"Running\"]),
    GridRow(id=\"r2\", cells=[\"Beta\", \"Paused\"])
  ]

  on opened
    start

  action start
    nav = push(nav, path(\"home\"))

  action pick(id: string)
    selected = some(id)

  action load_more
    page_count = page_count + 1

  view
    for e in stack(nav) key=e.id
      Home(rows=rows, selected=selected, sort_dir=sort_dir, pick=pick, load_more=load_more)

component Home
  props
    rows: GridRow[]
    selected: option<string>
    sort_dir: enum<\"asc\", \"desc\">
    pick: action(string)
    load_more: action
  state sort_key = \"name\"
  action sort_by(key: string, dir: string)
    sort_key = key
  view
    column
      data-grid rows=rows selected_id=selected sort_dir=sort_dir loading=false on_select=pick on_sort=sort_by on_load_more=load_more

component Unreachable
  view
    column
      acme-dead label=\"never mounted\"
";

    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/ui", ui_lib)],
        ..Default::default()
    };

    // 1. Allowed under closed sandboxed catalog with `allow_host_features: false`,
    //    `allow_library_widgets: true`, and declared capability `ui.grid`.
    let checked = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["ui.grid"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("library widget must compile under SANDBOXED:\n{}", r.text(&[("main.pr", valid_main)])));

    assert_eq!(
        checked.used_library_widgets,
        vec!["acme-grid".to_owned()],
        "aliased widget must record canonical tag name and ignore unreachable components"
    );
    assert_eq!(checked.required_capabilities, vec!["ui.grid".to_owned()]);

    // 2. Missing declared capability on library widget is refused.
    let missing_cap = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("undeclared widget capability must be refused");
    assert!(
        missing_cap.refusals.iter().any(|r| r.id == "capability.undeclared"),
        "expected capability.undeclared, got: {missing_cap:#?}"
    );

    // 3. HOSTED catalog (`allow_library_widgets: false`) refuses library host widgets.
    let hosted_catalog = CatalogSpec {
        name: "acme/hosted@1",
        standalone: false,
        allow_host_features: false,
        allow_library_widgets: false,
        require_declared_capabilities: false,
        shipped: primer_compile::ShippedAdmission::All,
        allowed_external_prefixes: Some(&["acme"]),
    };
    let hosted_err = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            external,
            catalog: hosted_catalog,
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("catalog with allow_library_widgets=false must refuse widget tag");
    assert!(
        hosted_err.refusals.iter().any(|r| r.id == "catalog.library_disallowed"),
        "expected catalog.library_disallowed, got: {hosted_err:#?}"
    );

    // 4. Missing non-optional prop raises `tag.missing`.
    let missing_prop_main = "\
use GridRow, acme-grid from \"acme/ui\"

routes nav
  home \"/\"

component App
  state rows: GridRow[] = []
  view
    for e in stack(nav) key=e.id
      MissingHome(rows=rows)

component MissingHome
  props
    rows: GridRow[]
  view
    column
      acme-grid rows=rows sort_dir=\"asc\"
";
    let missing_prop_err = check_with_options(
        &[("main.pr", missing_prop_main)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["ui.grid"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("omitting required non-optional widget prop `loading` must fail");
    assert!(
        missing_prop_err.refusals.iter().any(|r| r.id == "tag.missing"),
        "expected tag.missing, got: {missing_prop_err:#?}"
    );

    // 5. Event payload type mismatch raises `event.action`.
    let bad_event_main = "\
use GridRow, acme-grid from \"acme/ui\"

routes nav
  home \"/\"

component App
  state rows: GridRow[] = []
  view
    for e in stack(nav) key=e.id
      BadEventHome(rows=rows)

component BadEventHome
  props
    rows: GridRow[]
  state last = 0
  action bad_sort(key: string, count: number)
    last = count
  view
    column
      acme-grid rows=rows selected_id=none sort_dir=\"asc\" loading=false on_sort=bad_sort
";
    let bad_event_err = check_with_options(
        &[("main.pr", bad_event_main)],
        CheckOptions {
            external,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["ui.grid"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("mismatched second widget event payload parameter must fail");
    assert!(
        bad_event_err.refusals.iter().any(|r| r.id == "event.action"),
        "expected event.action, got: {bad_event_err:#?}"
    );
}

#[test]
fn first_class_needs_enforces_operation_clauses_side_consistency_and_transitive_resources() {
    let drafts_lib = "\
shape Scope
  head: number

resource scope: Scope  needs drafts.read
resource viewport: Scope  needs drafts.view, host_ui
send stage_plan(head: number): Scope  needs drafts.stage, draft
";
    let ext = ExternalPackages {
        prefixes: &["workspace"],
        modules: &[("workspace/drafts", drafts_lib)],
        ..Default::default()
    };

    // 1. Indented `needs` block on `export operation` compiles cleanly with zero unused warnings.
    let valid_block_op = "\
use Scope, scope, stage_plan from \"workspace/drafts\"

export operation bump(): Scope
  needs
    drafts.read
    drafts.stage
    draft
  let res = stage_plan(head=scope.head)
  res

event client started()

component App
  on started
    done
  action done
    exit
";
    let checked = check_with_options(
        &[("main.pr", valid_block_op)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read", "drafts.stage"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("valid indented needs block should check clean: {r:#?}"));
    assert!(checked.operation_unused_needs.is_empty());
    assert_eq!(checked.compiled_operations.descriptors.len(), 1);
    assert_eq!(
        checked.compiled_operations.descriptors[0].mode,
        primer_plan::OperationMode::StageDraft
    );
    assert_eq!(
        checked.compiled_operations.descriptors[0].required_capabilities,
        vec!["drafts.read", "drafts.stage"]
    );

    // 2. Omitting `draft` or a capability read from a library `resource`
    //    refuses with `operation.needs` and provides a fix edit.
    let missing_needs = "\
use Scope, scope, stage_plan from \"workspace/drafts\"

export operation bump(): Scope  needs drafts.stage
  let res = stage_plan(head=scope.head)
  res

event client started()

component App
  on started
    done
  action done
    exit
";
    let missing_err = check_with_options(
        &[("main.pr", missing_needs)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.read", "drafts.stage"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("missing drafts.read and draft must refuse with operation.needs");
    let op_needs = missing_err
        .refusals
        .iter()
        .find(|r| r.id == "operation.needs")
        .unwrap_or_else(|| panic!("expected operation.needs: {missing_err:#?}"));
    assert!(op_needs.message.contains("drafts.read"), "{}", op_needs.message);
    assert!(op_needs.message.contains("draft"), "{}", op_needs.message);
    let edit_text = op_needs.write.as_ref().expect("auto-fix edit").text.as_str();
    assert_eq!(edit_text, "needs drafts.read, drafts.stage, draft");

    // 3. Reading a `needs host_ui` resource inside an `export operation`
    //    refuses with `operation.host_ui`.
    let host_ui_res_op = "\
use Scope, viewport from \"workspace/drafts\"

export operation peek(): Scope  needs drafts.view
  Scope(head=viewport.head)

event client started()

component App
  on started
    done
  action done
    exit
";
    let host_ui_err = check_with_options(
        &[("main.pr", host_ui_res_op)],
        CheckOptions {
            external: ext,
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["drafts.view"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("reading host_ui resource in export operation must refuse");
    assert!(
        host_ui_err.refusals.iter().any(|r| r.id == "operation.host_ui"),
        "expected operation.host_ui: {host_ui_err:#?}"
    );

    // 4. Unused declared needs emit `operation.unused_need` while keeping
    //    `descriptor.required_capabilities` a strict subset of `checked.required_capabilities`.
    let unused_need_op = "\
shape Out
  ok: boolean

export operation pure_op(): Out
  needs
    ops.unused
    draft
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
";
    let checked_unused = check_with_options(
        &[("main.pr", unused_need_op)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("unused need should warn, not refuse: {r:#?}"));
    assert_eq!(checked_unused.operation_unused_needs.len(), 2);
    assert!(checked_unused.required_capabilities.is_empty());
    assert!(
        checked_unused.compiled_operations.descriptors[0]
            .required_capabilities
            .is_empty(),
        "descriptor caps must stay subset of checked.required_capabilities"
    );

    // 5. `needs cloud` infers `Side::Server` on side-free declarations, while
    //    contradictory explicit `client ... needs cloud` or `server ... needs ui` refuses.
    let cloud_inferred = "\
send sync_user(id: string)  needs server

event client started()

component App
  on started
    go
  action go
    sync_user(id=\"u1\")
    exit
";
    let cloud_checked = check_with_options(
        &[("main.pr", cloud_inferred)],
        CheckOptions::default(),
        "main",
    )
    .unwrap_or_else(|r| panic!("side-free send with needs server should infer server: {r:#?}"));
    assert_eq!(cloud_checked.sends[0].place, primer_compile::syntax::Side::Server);
    let cloud_standalone_err = check_with_options(
        &[("main.pr", cloud_inferred)],
        CheckOptions { catalog: CatalogSpec::STANDALONE, ..CheckOptions::default() },
        "main",
    )
    .expect_err("side-free send with needs server must be refused under standalone catalog");
    assert!(
        cloud_standalone_err
            .refusals
            .iter()
            .any(|r| r.id == "standalone.server_declaration"),
        "{cloud_standalone_err:#?}"
    );

    let bad_client_cloud = "\
send sync_user(id: string)  needs client, server
component App
";
    let bad_client_err = check_with_options(
        &[("main.pr", bad_client_cloud)],
        CheckOptions::default(),
        "main",
    )
    .expect_err("client + needs server must refuse");
    assert!(
        bad_client_err
            .refusals
            .iter()
            .any(|r| r.id == "capability.invalid_annotation"),
        "{bad_client_err:#?}"
    );

    let bad_server_ui = "\
send paint()  needs ui, server
component App
";
    let bad_server_err = check_with_options(
        &[("main.pr", bad_server_ui)],
        CheckOptions::default(),
        "main",
    )
    .expect_err("server + needs ui must refuse");
    assert!(
        bad_server_err
            .refusals
            .iter()
            .any(|r| r.id == "capability.invalid_annotation"),
        "{bad_server_err:#?}"
    );

    // Legacy side-first externs and removed `device`/`cloud` core names must refuse cleanly.
    for (label, src, expected_id) in [
        ("side-first send server", "send server ping()\ncomponent App\n", "send.place"),
        ("side-first source server", "source server lookup(): boolean\ncomponent App\n", "send.place"),
        ("side-first resource client", "resource client flag: boolean\ncomponent App\n", "resource.place"),
        ("removed needs cloud", "send ping()  needs cloud\ncomponent App\n", "capability.invalid_annotation"),
        ("removed needs device", "send ping()  needs device\ncomponent App\n", "capability.invalid_annotation"),
    ] {
        let err = check_with_options(&[("main.pr", src)], CheckOptions::default(), "main")
            .expect_err(&format!("{label} must refuse"));
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "{label}: expected {expected_id}, got {err:#?}"
        );
    }
}

#[test]
fn needs_codex_round1_regressions_cover_local_decls_grammar_mode_cloud_and_indented_externs() {
    // 1. App-local `resource ... needs ...` enforces domain caps, `draft`, `host_ui`,
    //    and `StageDraft` mode inside `export operation` and under sandboxed catalogs.
    let local_res_missing = "\
shape Out
  ok: boolean

resource flag: Out  needs flags.read, draft

export operation read_flag(): Out
  Out(ok=flag.ok)

event client started()

component App
  on started
    done
  action done
    exit
";
    let local_err = check_with_options(
        &[("main.pr", local_res_missing)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("local resource needs must fail closed for both capability.undeclared and operation.needs");
    assert!(
        local_err.refusals.iter().any(|r| r.id == "capability.undeclared" && r.message.contains("flags.read")),
        "expected capability.undeclared for local resource: {local_err:#?}"
    );
    assert!(
        local_err.refusals.iter().any(|r| r.id == "operation.needs" && r.message.contains("flags.read") && r.message.contains("draft")),
        "expected operation.needs for local resource: {local_err:#?}"
    );

    let local_res_ok = "\
shape Out
  ok: boolean

resource flag: Out  needs flags.read, draft

export operation read_flag(): Out  needs flags.read, draft
  Out(ok=flag.ok)

event client started()

component App
  on started
    done
  action done
    exit
";
    let local_checked = check_with_options(
        &[("main.pr", local_res_ok)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["flags.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("local resource with declared needs should pass: {r:#?}"));
    assert_eq!(local_checked.required_capabilities, vec!["flags.read"]);
    assert_eq!(
        local_checked.compiled_operations.descriptors[0].mode,
        primer_plan::OperationMode::StageDraft
    );
    assert_eq!(
        local_checked.compiled_operations.descriptors[0].required_capabilities,
        vec!["flags.read"]
    );

    let local_host_ui = "\
shape Out
  ok: boolean

resource vp: Out  needs host_ui

export operation peek(): Out
  Out(ok=vp.ok)

event client started()

component App
  on started
    done
  action done
    exit
";
    let local_host_ui_err = check_with_options(
        &[("main.pr", local_host_ui)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("local needs host_ui resource must be refused inside export operation");
    assert!(
        local_host_ui_err.refusals.iter().any(|r| r.id == "operation.host_ui"),
        "{local_host_ui_err:#?}"
    );

    // 2. Full capability pattern grammar (`foo.12`, `foo.2fa`, `<alias>.read`) +
    //    indented `needs` on `send`/`source`/`resource` + domain `.stage` NOT implying `draft`.
    let grammar_lib = "\
shape Out
  ok: boolean

resource info: Out
  needs workflow.stage

source fetch_by_id(id: string): Out
  needs foo.<id>

source fetch_alias(alias: string): Out  needs <alias>.read

send call_2fa(): Out
  needs sibling.2fa.run, draft
";
    let grammar_main = "\
use Out, info, fetch_by_id, fetch_alias, call_2fa from \"acme/caps\"

// Pure operation returning parameter named `needs` must NOT be parsed as a needs clause.
export operation identity(needs: Out): Out
  needs

// Reading `.stage` domain cap without `needs draft` stays `Read` mode.
export operation read_stage(): Out  needs workflow.stage, foo.12, alpha.read
  let a = fetch_by_id(id=\"12\")
  let b = fetch_alias(alias=\"alpha\")
  Out(ok=info.ok and a.ok and b.ok)

// Calling `needs sibling.2fa.run, draft` works with digit-leading segment `2fa`.
export operation run_2fa(): Out  needs sibling.2fa.run, draft
  let r = call_2fa()
  r

event client started()

component App
  on started
    done
  action done
    exit
";
    let grammar_checked = check_with_options(
        &[("main.pr", grammar_main)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["acme"],
                modules: &[("acme/caps", grammar_lib)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[
                "alpha.read",
                "foo.12",
                "sibling.2fa.run",
                "workflow.stage",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("full grammar + indented extern needs + `needs` param should pass: {r:#?}"));
    let read_stage_desc = grammar_checked
        .compiled_operations
        .descriptors
        .iter()
        .find(|d| d.name == "read_stage")
        .expect("read_stage descriptor");
    assert_eq!(
        read_stage_desc.mode,
        primer_plan::OperationMode::Read,
        "domain capability ending in .stage must not imply StageDraft"
    );

    // 3. Unused `draft` and `cloud` on pure operations warn with `operation.unused_need`
    //    and keep `OperationMode::Read` (never inflating mode from unused `draft`).
    let unused_core = "\
shape Out
  ok: boolean

export operation inspect(): Out  needs server, draft
  Out(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
";
    let unused_core_checked = check_with_options(
        &[("main.pr", unused_core)],
        CheckOptions {
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&[]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("unused cloud/draft should warn cleanly: {r:#?}"));
    assert_eq!(
        unused_core_checked.compiled_operations.descriptors[0].mode,
        primer_plan::OperationMode::Read,
        "unused declared draft must not publish operation as stage_draft"
    );
    let unused_caps: Vec<&str> = unused_core_checked
        .operation_unused_needs
        .iter()
        .map(|u| u.capability.as_str())
        .collect();
    assert!(unused_caps.contains(&"server"), "{unused_caps:?}");
    assert!(unused_caps.contains(&"draft"), "{unused_caps:?}");

    // 4. Operation reading a `needs cloud` resource requires `needs cloud`, keeps `cloud`
    //    out of `required_capabilities`, and preserves `cloud` in missing-need edits.
    let cloud_op_missing = "\
shape Out
  ok: boolean

resource srv: Out  needs srv.read, server

export operation peek(): Out  needs server
  Out(ok=srv.ok)

event client started()

component App
  on started
    done
  action done
    exit
";
    let cloud_op_err = check_with_options(
        &[("main.pr", cloud_op_missing)],
        CheckOptions::default(),
        "main",
    )
    .expect_err("missing srv.read must refuse while preserving cloud in edit");
    let op_needs = cloud_op_err
        .refusals
        .iter()
        .find(|r| r.id == "operation.needs")
        .expect("operation.needs");
    assert_eq!(
        op_needs.write.as_ref().expect("edit").text,
        "needs srv.read, server"
    );

    // 5. Round 2 regressions: operator-prefixed domains (`in-app.read`) in indented
    //    `needs` clauses AND types named `needs` in declaration headers (`: needs`).
    let round2_lib = "\
shape needs
  ok: boolean

source fetch_in_app(): needs
  needs in-app.read
";
    let round2_main = "\
use needs, fetch_in_app from \"acme/r2\"

resource flag: needs  needs in-app.read

export operation check_in_app(): needs
  needs in-app.read
  let res = fetch_in_app()
  needs(ok=flag.ok and res.ok)

export operation pure_needs(): needs
  needs(ok=true)

event client started()

component App
  on started
    done
  action done
    exit
";
    let round2_checked = check_with_options(
        &[("main.pr", round2_main)],
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["acme"],
                modules: &[("acme/r2", round2_lib)],
                ..Default::default()
            },
            catalog: CatalogSpec::SANDBOXED,
            declared_capabilities: Some(&["in-app.read"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("operator-prefixed domain and shape named `needs` must compile: {r:#?}"));
    assert_eq!(round2_checked.required_capabilities, vec!["in-app.read"]);
}

#[test]
fn nuxie_records_stdlib_enforces_types_static_handles_capabilities_and_catalog_isolation() {
    use primer_compile::ShippedAdmission;

    let valid_main = r#"use publicRecord, publicRecords, customerRecord, customerRecords from "nuxie/records"

shape CampaignCard
  headline: string
  creator_name: option<string>
  offer_product_id: string

shape Wrapped2026
  total_workouts: number
  archetype: string

routes nav
  home "/"

event client started()

component App
  state active_slug = "tiktok_winter"
  resource wrapped: option<Wrapped2026> = customerRecord("wrapped_2026", "2026")
  resource promo: option<CampaignCard> = publicRecord("campaigns", active_slug)
  resource campaigns: CampaignCard[] = publicRecords("campaigns")
  resource all_wrapped: Wrapped2026[] = customerRecords("wrapped_2026")

  on started
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(wrapped=wrapped, promo=promo, total=length(campaigns) + length(all_wrapped))

component Home
  props
    wrapped: option<Wrapped2026>
    promo: option<CampaignCard>
    total: number

  derive wrapped_label = match wrapped { case some(w) => `${w.archetype}: ${w.total_workouts}`, case none => "No recap yet" }
  derive promo_label = match promo { case some(c) => c.headline, case none => "No promo" }

  view
    column
      text wrapped_label id="wrapped"
      text promo_label id="promo"
      text `${total}` id="total"
"#;

    // 1. Valid Customer Experience compiles cleanly, derives exact domain capabilities,
    //    and emits `Place::Server` + `AnsweredBy::Library("nuxie/records")` extern rows.
    let checked = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&[
                "records.customer.wrapped_2026",
                "records.public.campaigns",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("valid nuxie/records program should check clean: {r:#?}"));
    assert_eq!(
        checked.required_capabilities,
        vec![
            "records.customer.wrapped_2026".to_owned(),
            "records.public.campaigns".to_owned(),
        ]
    );

    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("nuxie/records emit failed: {r:#?}"));
    let t = plan.tables();
    for expected in ["customerRecord", "publicRecord", "publicRecords", "customerRecords"] {
        let row = t
            .externs
            .iter()
            .find(|row| t.string(row.name) == Some(expected))
            .unwrap_or_else(|| panic!("missing nuxie/records extern {expected}"));
        assert_eq!(row.place, Place::Server, "{expected} must run on server");
        assert!(row.source, "{expected} must be a source");
        match row.by {
            AnsweredBy::Library(lib) => assert_eq!(t.string(lib), Some("nuxie/records")),
            other => panic!("expected AnsweredBy::Library(\"nuxie/records\") for {expected}, got {other:?}"),
        }
    }

    // 2. Missing `[capabilities].required` entry refuses with `capability.undeclared`.
    let undeclared = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&["records.public.campaigns"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("omitting records.customer.wrapped_2026 must refuse");
    assert!(
        undeclared
            .refusals
            .iter()
            .any(|r| r.id == "capability.undeclared" && r.message.contains("records.customer.wrapped_2026")),
        "{undeclared:#?}"
    );

    // 3. Dynamic or malformed `type_handle` refuses with `capability.dynamic_argument`.
    let dynamic_handle = r#"use customerRecord from "nuxie/records"

shape Wrapped2026
  total_workouts: number

component App
  state kind = "wrapped_2026"
  resource wrapped: option<Wrapped2026> = customerRecord(kind, "2026")
"#;
    let dyn_err = check_with_options(&[("main.pr", dynamic_handle)], CheckOptions::default(), "main")
        .expect_err("dynamic type_handle must refuse");
    assert!(
        dyn_err.refusals.iter().any(|r| r.id == "capability.dynamic_argument"),
        "{dyn_err:#?}"
    );

    for bad_literal in ["Bad_Type", "bad.dotted", ""] {
        let bad_src = format!(
            "use publicRecords from \"nuxie/records\"\n\nshape Card\n  title: string\n\ncomponent App\n  resource cards: Card[] = publicRecords(\"{bad_literal}\")\n"
        );
        let bad_err = check_with_options(&[("main.pr", &bad_src)], CheckOptions::default(), "main")
            .expect_err("invalid type_handle literal must refuse");
        assert!(
            bad_err.refusals.iter().any(|r| r.id == "capability.dynamic_argument"),
            "expected capability.dynamic_argument for `{bad_literal}`: {bad_err:#?}"
        );
    }

    // 4. Missing or mismatched target types refuse with `resource.shape_missing` / `records.shape`
    //    and bare-shape quick-fix edits supply `option<Shape>` / `Shape[]`.
    let missing_singular = r#"use customerRecord from "nuxie/records"

shape Wrapped2026
  total_workouts: number

component App
  resource wrapped = customerRecord("wrapped_2026", "2026")
"#;
    let missing_s_err = check_with_options(&[("main.pr", missing_singular)], CheckOptions::default(), "main")
        .expect_err("missing singular record type must refuse");
    assert!(
        missing_s_err
            .refusals
            .iter()
            .any(|r| r.id == "resource.shape_missing" && r.message.contains("option<")),
        "{missing_s_err:#?}"
    );

    let missing_plural = r#"use publicRecords from "nuxie/records"

shape CampaignCard
  headline: string

component App
  resource campaigns = publicRecords("campaigns")
"#;
    let missing_p_err = check_with_options(&[("main.pr", missing_plural)], CheckOptions::default(), "main")
        .expect_err("missing plural record type must refuse");
    assert!(
        missing_p_err
            .refusals
            .iter()
            .any(|r| r.id == "resource.shape_missing" && r.message.contains("[]")),
        "{missing_p_err:#?}"
    );

    let bare_singular = r#"use customerRecord from "nuxie/records"

shape Wrapped2026
  total_workouts: number

component App
  resource wrapped: Wrapped2026 = customerRecord("wrapped_2026", "2026")
"#;
    let bare_s_err = check_with_options(&[("main.pr", bare_singular)], CheckOptions::default(), "main")
        .expect_err("bare shape on singular record lookup must refuse");
    let bare_s_refusal = bare_s_err
        .refusals
        .iter()
        .find(|r| r.id == "records.shape")
        .expect("records.shape refusal");
    assert_eq!(
        bare_s_refusal.write.as_ref().map(|e| e.text.as_str()),
        Some("option<Wrapped2026>")
    );

    let bare_plural = r#"use publicRecords from "nuxie/records"

shape CampaignCard
  headline: string

component App
  resource campaigns: CampaignCard = publicRecords("campaigns")
"#;
    let bare_p_err = check_with_options(&[("main.pr", bare_plural)], CheckOptions::default(), "main")
        .expect_err("bare shape on plural record lookup must refuse");
    let bare_p_refusal = bare_p_err
        .refusals
        .iter()
        .find(|r| r.id == "records.shape")
        .expect("records.shape refusal");
    assert_eq!(
        bare_p_refusal.write.as_ref().map(|e| e.text.as_str()),
        Some("CampaignCard[]")
    );

    for (wrong_type, call) in [
        ("Wrapped2026[]", "customerRecord(\"wrapped_2026\", \"2026\")"),
        ("option<string>", "customerRecord(\"wrapped_2026\", \"2026\")"),
        ("option<Wrapped2026>", "publicRecords(\"campaigns\")"),
        ("string[]", "publicRecords(\"campaigns\")"),
    ] {
        let bad_ty_src = format!(
            "use customerRecord, publicRecords from \"nuxie/records\"\n\nshape Wrapped2026\n  total_workouts: number\n\ncomponent App\n  resource item: {wrong_type} = {call}\n"
        );
        let bad_ty_err = check_with_options(&[("main.pr", &bad_ty_src)], CheckOptions::default(), "main")
            .expect_err("incompatible record target type must refuse");
        assert!(
            bad_ty_err.refusals.iter().any(|r| r.id == "records.shape"),
            "expected records.shape for `{wrong_type} = {call}`: {bad_ty_err:#?}"
        );
    }

    // 5. Strict catalog isolation: `"nuxie/records"` is ONLY admitted in `customer-cloud`
    //    (`CatalogSpec::HOSTED`) and rejected in standalone, sandboxed, closed, workspace-tool,
    //    and editor-panel catalogs.
    const WORKSPACE_TOOL_CATALOG: CatalogSpec<'static> = CatalogSpec {
        name: "nuxie/workspace@1",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &["nux/text", "nux/graphics"],
            items: &[("nux/app", primer_compile::PORTABLE_NUX_APP_ITEMS)],
        },
        allowed_external_prefixes: Some(&["workspace"]),
    };
    let import_only = "use publicRecord from \"nuxie/records\"\ncomponent App\n";
    for (catalog, budget, expected_id) in [
        (CatalogSpec::STANDALONE, AdmissionBudget::Mobile, "standalone.platform_library"),
        (CatalogSpec::STANDALONE, AdmissionBudget::Desktop, "standalone.platform_library"),
        (CatalogSpec::SANDBOXED, AdmissionBudget::Mobile, "catalog.library_disallowed"),
        (CatalogSpec::CLOSED, AdmissionBudget::Mobile, "catalog.library_disallowed"),
        (WORKSPACE_TOOL_CATALOG, AdmissionBudget::Desktop, "catalog.library_disallowed"),
    ] {
        let err = check_with_options(
            &[("main.pr", import_only)],
            CheckOptions {
                catalog,
                budget,
                ..CheckOptions::default()
            },
            "main",
        )
        .expect_err("nuxie/records must be refused outside hosted catalog");
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "expected {expected_id} for catalog {} ({budget:?}): {err:#?}",
            catalog.name
        );
    }
}

#[test]
fn customer_w54_function_target_externs_validate_derive_capabilities_and_emit_plan_metadata() {
    use primer_plan::FunctionTarget;

    let valid_main = r#"shape ChatMessage
  id: string
  body: string

shape ThreadMessages
  messages: ChatMessage[]

shape SendAck
  ok: boolean
  message_id: option<string>

source listMessages(thread_id: string): ThreadMessages  needs server, functions.support.list_messages
send sendMessage(thread_id: string, body: string): SendAck  needs server, functions.support.send_message
send recordDecision(id: string)  needs server, functions.offer-review.submit_decision

event client started()

component App
  resource thread = listMessages(thread_id="t1")
  mutation sent: SendAck

  on started
    submit

  action submit
    send sent = sendMessage(thread_id="t1", body="hello")
    recordDecision(id="offer_1")
"#;

    // 1. Valid pure W54 `needs cloud, functions.<tool>.<fn>` checks clean, derives exact
    //    domain capabilities (excluding core `cloud`), and emits `AnsweredBy::Function`
    //    surviving binary `encode_plan`/`decode_plan`/`Plan::load` round-trip.
    let checked = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&[
                "functions.offer-review.submit_decision",
                "functions.support.list_messages",
                "functions.support.send_message",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("valid W54 function externs should check clean: {r:#?}"));
    assert_eq!(
        checked.required_capabilities,
        vec![
            "functions.offer-review.submit_decision".to_owned(),
            "functions.support.list_messages".to_owned(),
            "functions.support.send_message".to_owned(),
        ]
    );

    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("function extern emit failed: {r:#?}"));
    let expected_targets = vec![
        (
            "listMessages",
            FunctionTarget {
                tool_handle: "support".to_owned(),
                function_name: "list_messages".to_owned(),
            },
        ),
        (
            "sendMessage",
            FunctionTarget {
                tool_handle: "support".to_owned(),
                function_name: "send_message".to_owned(),
            },
        ),
        (
            "recordDecision",
            FunctionTarget {
                tool_handle: "offer-review".to_owned(),
                function_name: "submit_decision".to_owned(),
            },
        ),
    ];
    assert_eq!(plan.function_targets(), expected_targets);
    for (idx, row) in plan.tables().externs.iter().enumerate() {
        assert_eq!(row.place, Place::Server);
        assert_eq!(
            plan.function_target(primer_plan::ExternId(u32::try_from(idx).unwrap())),
            Some(expected_targets[idx].1.clone())
        );
    }

    let bytes = primer_plan::encode_plan(plan.tables()).expect("encode function plan");
    let decoded = primer_plan::decode_plan(&bytes).expect("decode function plan");
    let provides = primer_plan::Provides::nothing().performing([
        ("listMessages", Place::Server),
        ("sendMessage", Place::Server),
    ]);
    let reloaded = primer_plan::Plan::load(decoded, &provides).expect("load decoded function plan");
    assert_eq!(reloaded.function_targets(), expected_targets);

    // 2. Omitting a required `functions.<tool>.<fn>` from `[capabilities].required` refuses.
    let undeclared = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&[
                "functions.offer-review.submit_decision",
                "functions.support.list_messages",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("omitting functions.support.send_message must refuse");
    assert!(
        undeclared
            .refusals
            .iter()
            .any(|r| r.id == "capability.undeclared" && r.message.contains("functions.support.send_message")),
        "{undeclared:#?}"
    );

    // 3. Refused in standalone / sandboxed / closed catalogs as a server declaration.
    for catalog in [CatalogSpec::STANDALONE, CatalogSpec::SANDBOXED, CatalogSpec::CLOSED] {
        let err = check_with_options(
            &[("main.pr", valid_main)],
            CheckOptions {
                catalog,
                declared_capabilities: Some(&[
                    "functions.offer-review.submit_decision",
                    "functions.support.list_messages",
                    "functions.support.send_message",
                ]),
                ..CheckOptions::default()
            },
            "main",
        )
        .expect_err("cloud function externs must be refused in non-hosted catalogs");
        assert!(
            err.refusals.iter().any(|r| r.id == "standalone.server_declaration"),
            "expected standalone.server_declaration for {}: {err:#?}",
            catalog.name
        );
    }

    // 4. Malformed function target annotations refuse cleanly with `capability.invalid_annotation`.
    let invalid_cases = [
        (
            "missing cloud",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs functions.support.go\ncomponent App\n",
        ),
        (
            "reserved self tool handle",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.self.go\ncomponent App\n",
        ),
        (
            "missing fn segment",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.support\ncomponent App\n",
        ),
        (
            "too many segments",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.support.v1.go\ncomponent App\n",
        ),
        (
            "hyphenated fn segment",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.support.send-msg\ncomponent App\n",
        ),
        (
            "dynamic param placeholder",
            "shape Ack\n  ok: boolean\nsend go(name: string): Ack  needs server, functions.support.<name>\ncomponent App\n",
        ),
        (
            "multiple functions targets",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.support.a, functions.support.b\ncomponent App\n",
        ),
        (
            "inline steps body",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs server, functions.support.go\n  Ack(ok=true)\ncomponent App\n",
        ),
        (
            "contradictory explicit client",
            "shape Ack\n  ok: boolean\nsend go(): Ack  needs client, server, functions.support.go\ncomponent App\n",
        ),
    ];
    for (label, src) in invalid_cases {
        let err = check_with_options(&[("main.pr", src)], CheckOptions::default(), "main")
            .expect_err(&format!("invalid function target `{label}` must refuse"));
        assert!(
            err.refusals.iter().any(|r| r.id == "capability.invalid_annotation"),
            "expected capability.invalid_annotation for `{label}`: {err:#?}"
        );
    }
}

#[test]
fn nuxie_realtime_stdlib_enforces_static_args_capabilities_and_catalog_isolation() {
    use primer_compile::ShippedAdmission;

    assert_eq!(primer_compile::library::REALTIME, "nuxie/realtime");
    assert_eq!(primer_compile::library::WATCH_TOPIC, ("nuxie/realtime", "watchTopic"));

    let valid_main = r#"use watchTopic from "nuxie/realtime"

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
      text `${tick}` id="tick"
      text `${count}` id="count"
"#;

    // 1. Valid hosted Customer Experience compiles cleanly, derives `realtime.support.inbox`
    //    alongside `functions.support.list_messages`, and emits `Place::Server` + `source = true`
    //    + `AnsweredBy::Library("nuxie/realtime")`.
    let checked = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&[
                "functions.support.list_messages",
                "realtime.support.inbox",
            ]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("valid nuxie/realtime program should check clean: {r:#?}"));
    assert_eq!(
        checked.required_capabilities,
        vec![
            "functions.support.list_messages".to_owned(),
            "realtime.support.inbox".to_owned(),
        ]
    );

    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("nuxie/realtime emit failed: {r:#?}"));
    let t = plan.tables();
    let row = t
        .externs
        .iter()
        .find(|row| t.string(row.name) == Some("watchTopic"))
        .expect("missing nuxie/realtime watchTopic extern");
    assert_eq!(row.place, Place::Server, "watchTopic must run on server");
    assert!(row.source, "watchTopic must be a source");
    match row.by {
        AnsweredBy::Library(lib) => assert_eq!(t.string(lib), Some("nuxie/realtime")),
        other => panic!("expected AnsweredBy::Library(\"nuxie/realtime\") for watchTopic, got {other:?}"),
    }

    // 2. Omitting `realtime.support.inbox` from `[capabilities].required` refuses with
    //    `capability.undeclared`.
    let undeclared = check_with_options(
        &[("main.pr", valid_main)],
        CheckOptions {
            catalog: CatalogSpec::HOSTED,
            declared_capabilities: Some(&["functions.support.list_messages"]),
            ..CheckOptions::default()
        },
        "main",
    )
    .expect_err("omitting realtime.support.inbox must refuse");
    assert!(
        undeclared
            .refusals
            .iter()
            .any(|r| r.id == "capability.undeclared" && r.message.contains("realtime.support.inbox")),
        "{undeclared:#?}"
    );

    // 3. Dynamic `tool` or dynamic `topic` refuses with `capability.dynamic_argument`.
    let dynamic_tool = r#"use watchTopic from "nuxie/realtime"

component App
  state tool_handle = "support"
  resource live_tick = watchTopic(tool_handle, "inbox")
"#;
    let dyn_tool_err = check_with_options(&[("main.pr", dynamic_tool)], CheckOptions::default(), "main")
        .expect_err("dynamic tool must refuse");
    assert!(
        dyn_tool_err.refusals.iter().any(|r| r.id == "capability.dynamic_argument"),
        "{dyn_tool_err:#?}"
    );

    let dynamic_topic = r#"use watchTopic from "nuxie/realtime"

component App
  state topic_name = "inbox"
  resource live_tick = watchTopic("support", topic_name)
"#;
    let dyn_topic_err = check_with_options(&[("main.pr", dynamic_topic)], CheckOptions::default(), "main")
        .expect_err("dynamic topic must refuse");
    assert!(
        dyn_topic_err.refusals.iter().any(|r| r.id == "capability.dynamic_argument"),
        "{dyn_topic_err:#?}"
    );

    // 4. Invalid static string literals for `tool` or `topic` refuse with `capability.dynamic_argument`.
    for (tool, topic) in [
        ("Support", "inbox"),
        ("support", "Inbox"),
        ("bad.tool", "inbox"),
        ("support", "bad.topic"),
        ("bad/tool", "inbox"),
        ("support", "bad/topic"),
        ("", "inbox"),
        ("support", ""),
        ("support", "inbox-"),
    ] {
        let bad_src = format!(
            "use watchTopic from \"nuxie/realtime\"\n\ncomponent App\n  resource live_tick = watchTopic(\"{tool}\", \"{topic}\")\n"
        );
        let bad_err = check_with_options(&[("main.pr", &bad_src)], CheckOptions::default(), "main")
            .expect_err(&format!("invalid watchTopic(\"{tool}\", \"{topic}\") must refuse"));
        assert!(
            bad_err.refusals.iter().any(|r| r.id == "capability.dynamic_argument"),
            "expected capability.dynamic_argument for watchTopic(\"{tool}\", \"{topic}\"): {bad_err:#?}"
        );
    }

    // 5. Strict catalog isolation: `"nuxie/realtime"` is ONLY admitted in `customer-cloud`
    //    (`CatalogSpec::HOSTED`) and rejected in standalone, sandboxed, closed, workspace-tool,
    //    and editor-panel catalogs.
    const WORKSPACE_TOOL_CATALOG: CatalogSpec<'static> = CatalogSpec {
        name: "nuxie/workspace@1",
        standalone: true,
        allow_host_features: false,
        allow_library_widgets: true,
        require_declared_capabilities: true,
        shipped: ShippedAdmission::Allowlist {
            libraries: &["nux/text", "nux/graphics"],
            items: &[("nux/app", primer_compile::PORTABLE_NUX_APP_ITEMS)],
        },
        allowed_external_prefixes: Some(&["workspace"]),
    };
    let import_only = "use watchTopic from \"nuxie/realtime\"\ncomponent App\n";
    for (catalog, budget, expected_id) in [
        (CatalogSpec::STANDALONE, AdmissionBudget::Mobile, "standalone.platform_library"),
        (CatalogSpec::STANDALONE, AdmissionBudget::Desktop, "standalone.platform_library"),
        (CatalogSpec::SANDBOXED, AdmissionBudget::Mobile, "catalog.library_disallowed"),
        (CatalogSpec::CLOSED, AdmissionBudget::Mobile, "catalog.library_disallowed"),
        (WORKSPACE_TOOL_CATALOG, AdmissionBudget::Desktop, "catalog.library_disallowed"),
    ] {
        let err = check_with_options(
            &[("main.pr", import_only)],
            CheckOptions {
                catalog,
                budget,
                ..CheckOptions::default()
            },
            "main",
        )
        .expect_err("nuxie/realtime must be refused outside hosted catalog");
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "expected {expected_id} for catalog {} ({budget:?}): {err:#?}",
            catalog.name
        );
    }
}

#[test]
fn ui_library_packages_composable_themes_fonts_package_assets_and_standalone_lib_check() {
    use primer_compile::{Asset, AssetKind, ExternalModule, package_asset_path};

    let brand_pr = "\
export theme
  primary = \"light-dark(#2563EB, #60A5FA)\"
  surface = \"light-dark(#FFFFFF, #111827)\"
  accent = #F59E0B

font \"BrandSans\"
  400 = \"fonts/Brand.ttf\"

export style primary-btn
  padding=\"12 20\"
  border-radius=12
  background-color=\"primary\"
  color=\"surface\"

export keyframes shimmer
  0% opacity=0.7
  100% opacity=1

export haptic tap_soft = \"light\"
";
    let button_pr = "\
use primary-btn, shimmer from \"../brand\"

export component PrimaryButton
  props
    label: string
    pressed: action
  view
    button class=primary-btn press=pressed animation=\"shimmer 200ms\"
      row gap=8 align-items=\"center\"
        image \"logos/mark.png\" width=18 height=18
        text label font-family=\"BrandSans\" color=\"accent\"

preview \"Default\"
  PrimaryButton(label=\"Continue\")
";

    let pkg_modules = [
        ExternalModule {
            specifier: "acme/kit",
            aliases: &[],
            package: "acme/kit",
            internal_path: "brand",
            public: true,
            text: brand_pr,
        },
        ExternalModule {
            specifier: "acme/kit/components/primary-button",
            aliases: &[],
            package: "acme/kit",
            internal_path: "components/primary-button",
            public: true,
            text: button_pr,
        },
    ];
    let font_canonical = package_asset_path("acme/kit", "fonts/Brand.ttf");
    let mark_canonical = package_asset_path("acme/kit", "logos/mark.png");
    let unused_canonical = package_asset_path("acme/kit", "logos/unused.png");
    let pkg_assets = [
        Asset { path: font_canonical.as_str(), kind: AssetKind::Font, bytes: 1024 },
        Asset {
            path: mark_canonical.as_str(),
            kind: AssetKind::Picture { width: 32, height: 32 },
            bytes: 512,
        },
        Asset {
            path: unused_canonical.as_str(),
            kind: AssetKind::Picture { width: 32, height: 32 },
            bytes: 512,
        },
    ];
    let root_deps: &[&str] = &["acme/kit"];
    let external = ExternalPackages {
        prefixes: &["acme/kit"],
        modules: &[],
        package_modules: &pkg_modules,
        direct_dependencies: &[("", root_deps)],
        assets: &pkg_assets,
    };

    // 1. Consuming app extending the library theme with overrides & additions compiles cleanly
    //    and bundles ONLY reachable package assets (never `logos/unused.png`).
    let main_extending = "\
use PrimaryButton from \"acme/kit/components/primary-button\"

theme from \"acme/kit\"
  primary = #FF0000
  promo = #00CC66

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action go
    exit
  view
    for e in stack(nav) key=e.id
      Home(go=go)

component Home
  props
    go: action
  view
    column background-color=\"surface\" padding=16 gap=12
      text \"Offer\" color=\"promo\" font-family=\"BrandSans\"
      PrimaryButton(label=\"Start\", pressed=go)
";
    let checked = check_with_options(
        &[("main.pr", main_extending)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("theme from UI [lib] must check clean: {}", r.text(&[("main.pr", main_extending)])));
    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let asset_paths: Vec<&str> = plan
        .tables()
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Font { path }
            | primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        asset_paths.contains(&font_canonical.as_str()),
        "expected reachable library font in emitted assets, got {asset_paths:?}"
    );
    assert!(
        asset_paths.contains(&mark_canonical.as_str()),
        "expected reachable library picture in emitted assets, got {asset_paths:?}"
    );
    assert!(
        !asset_paths.contains(&unused_canonical.as_str()),
        "unreachable library asset must NOT be emitted: {asset_paths:?}"
    );

    // Verify overridden `primary` (#FF0000) won over library's #2563EB, while inherited `surface`
    // and added `promo` are both present in the checked token table.
    let token_names: Vec<&str> = checked.tokens.iter().map(|t| t.name.text.as_str()).collect();
    assert!(token_names.contains(&"primary") && token_names.contains(&"surface") && token_names.contains(&"promo"));
    let primary_tok = checked.tokens.iter().find(|t| t.name.text == "primary").expect("primary token");
    assert!(primary_tok.colors.light.eq_ignore_ascii_case("#FF0000"), "got {:?}", primary_tok.colors);
    assert!(primary_tok.colors.dark.is_none());

    // 2. Empty `theme from "acme/kit"` (pure inheritance) also compiles cleanly.
    let main_inherit_empty = "\
use PrimaryButton from \"acme/kit/components/primary-button\"

theme from \"acme/kit\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action go
    exit
  view
    for e in stack(nav) key=e.id
      PrimaryButton(label=\"Start\", pressed=go)
";
    check_with_options(
        &[("main.pr", main_inherit_empty)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("empty theme from must check clean: {r:#?}"));

    // 3. Standalone app `theme` + imported library component (without importing kit root directly):
    //    auto-loads package root `brand.pr` so library font & fallback tokens resolve while app tokens win.
    let main_standalone_theme = "\
use PrimaryButton from \"acme/kit/components/primary-button\"

theme
  primary = #10B981
  surface = #0F172A

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  action go
    exit
  view
    for e in stack(nav) key=e.id
      PrimaryButton(label=\"Go\", pressed=go)
";
    let standalone_checked = check_with_options(
        &[("main.pr", main_standalone_theme)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("standalone app theme + imported lib component must check clean: {r:#?}"));
    let primary_tok = standalone_checked
        .tokens
        .iter()
        .find(|t| t.name.text == "primary")
        .expect("primary");
    assert!(primary_tok.colors.light.eq_ignore_ascii_case("#10B981"), "got {:?}", primary_tok.colors);
    assert!(
        standalone_checked.tokens.iter().any(|t| t.name.text == "accent"),
        "library fallback token `accent` must resolve inside PrimaryButton"
    );

    // 4. Combining local `theme` + `use theme from "acme/kit"` refuses with `syntax.twice`.
    let main_both = "\
use theme from \"acme/kit\"

theme
  primary = #111111

component App
";
    let both_err = check_with_options(
        &[("main.pr", main_both)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .expect_err("combining local theme + use theme must refuse");
    assert!(
        both_err.refusals.iter().any(|r| r.id == "syntax.twice"),
        "expected syntax.twice, got {both_err:#?}"
    );

    // 5. Circular `theme from` chains refuse with `theme.circle` (both self-cycle and cross-package cycle).
    let self_cyc = "theme from \"main\"\n  c = #333333\ncomponent App\n";
    let self_cyc_err = check_with_options(
        &[("main.pr", self_cyc)],
        CheckOptions::default(),
        "main",
    )
    .expect_err("self-referential theme from must refuse");
    assert!(
        self_cyc_err.refusals.iter().any(|r| r.id == "theme.circle"),
        "expected theme.circle for self-cycle, got {self_cyc_err:#?}"
    );

    let cyc_mods = [
        ExternalModule {
            specifier: "pkg_a",
            aliases: &[],
            package: "pkg_a",
            internal_path: "main",
            public: true,
            text: "export theme from \"pkg_b\"\n  a = #111111\n",
        },
        ExternalModule {
            specifier: "pkg_b",
            aliases: &[],
            package: "pkg_b",
            internal_path: "main",
            public: true,
            text: "export theme from \"pkg_a\"\n  b = #222222\n",
        },
    ];
    let root_a: &[&str] = &["pkg_a"];
    let a_b: &[&str] = &["pkg_b"];
    let b_a: &[&str] = &["pkg_a"];
    let cyc_ext = ExternalPackages {
        prefixes: &["pkg_a", "pkg_b"],
        modules: &[],
        package_modules: &cyc_mods,
        direct_dependencies: &[("", root_a), ("pkg_a", a_b), ("pkg_b", b_a)],
        assets: &[],
    };
    let cyc_main = "theme from \"pkg_a\"\n  c = #333333\ncomponent App\n";
    let cyc_err = check_with_options(
        &[("main.pr", cyc_main)],
        CheckOptions { external: cyc_ext, ..CheckOptions::default() },
        "main",
    )
    .expect_err("cross-package circular theme from chain must refuse");
    assert!(
        cyc_err.refusals.iter().any(|r| r.id == "theme.circle"),
        "expected theme.circle, got {cyc_err:#?}"
    );

    // 6. Conflicting font name between app and library refuses with `font.twice`.
    let main_font_conflict = "\
use PrimaryButton from \"acme/kit/components/primary-button\"

font \"BrandSans\"
  400 = \"local.ttf\"

component App
";
    let local_assets = [Asset { path: "local.ttf", kind: AssetKind::Font, bytes: 1024 }];
    let font_conflict_err = check_with_options(
        &[("main.pr", main_font_conflict)],
        CheckOptions { assets: &local_assets, external, ..CheckOptions::default() },
        "main",
    )
    .expect_err("conflicting font with same family name must refuse");
    assert!(
        font_conflict_err.refusals.iter().any(|r| r.id == "font.twice"),
        "expected font.twice, got {font_conflict_err:#?}"
    );

    // 7. Standalone `[lib]` check (`library_package: Some("acme/kit")`) verifies theme/font/style/component/preview
    //    with package import semantics (accepting `acme/kit` and `./` / `../`, refusing bare `brand`),
    //    and refuses app-root-only declarations (`routes`, `.test.pr` `test` blocks) with `library.declaration`.
    let lib_assets = [
        Asset { path: "fonts/Brand.ttf", kind: AssetKind::Font, bytes: 1024 },
        Asset { path: "logos/mark.png", kind: AssetKind::Picture { width: 32, height: 32 }, bytes: 512 },
    ];
    let lib_files = [
        ("brand.pr", brand_pr),
        ("components/primary-button.pr", button_pr),
        (
            "components/pkg-self-import.pr",
            "use primary-btn from \"acme/kit\"\nexport component SelfImported\n  view\n    box class=primary-btn\n      text \"OK\"\n",
        ),
    ];
    check_with_options(
        &lib_files,
        CheckOptions { assets: &lib_assets, library_package: Some("acme/kit"), ..CheckOptions::default() },
        "brand",
    )
    .unwrap_or_else(|r| panic!("standalone [lib] check must pass: {}", r.text(&lib_files)));

    let bare_local_in_lib = [
        ("brand.pr", brand_pr),
        ("components/bad.pr", "use primary-btn from \"brand\"\nexport component Bad\n  view\n    text \"x\"\n"),
    ];
    let bare_err = check_with_options(
        &bare_local_in_lib,
        CheckOptions { assets: &lib_assets, library_package: Some("acme/kit"), ..CheckOptions::default() },
        "brand",
    )
    .expect_err("standalone [lib] must refuse bare non-relative local module imports");
    assert!(
        bare_err.refusals.iter().any(|r| r.id == "use.not_found"),
        "expected use.not_found for bare import in standalone [lib], got {bare_err:#?}"
    );

    let bad_lib_files = [
        ("brand.pr", "routes nav\n  home \"/\"\n"),
    ];
    let bad_lib_err = check_with_options(
        &bad_lib_files,
        CheckOptions { library_package: Some("acme/kit"), ..CheckOptions::default() },
        "brand",
    )
    .expect_err("standalone [lib] with routes must refuse");
    assert!(
        bad_lib_err.refusals.iter().any(|r| r.id == "library.declaration"),
        "expected library.declaration, got {bad_lib_err:#?}"
    );

    let test_file_in_lib = [
        ("brand.pr", brand_pr),
        ("main.test.pr", "test \"forbidden\"\n  expect ended\n"),
    ];
    let test_lib_err = check_with_options(
        &test_file_in_lib,
        CheckOptions { assets: &lib_assets, library_package: Some("acme/kit"), ..CheckOptions::default() },
        "brand",
    )
    .expect_err("standalone [lib] containing .test.pr test block must refuse");
    assert!(
        test_lib_err.refusals.iter().any(|r| r.id == "library.declaration"),
        "expected library.declaration for .test.pr inside [lib], got {test_lib_err:#?}"
    );
}

#[test]
fn ui_library_reachability_expr_assets_theme_composition_and_privacy_regressions() {
    use primer_compile::{Asset, AssetKind, ExternalModule, emit_for_host, package_asset_path};
    use primer_compile::lowering::Lowering;
    use primer_compile::map::ElementKey;

    // 1. Unreachable library component `Extra` sharing a module with imported `Badge`
    //    must NOT bundle its font or image into `plan.tables().assets`.
    // 2. Dynamic image expressions (`image (flag ? "a.png" : "b.png")` and `derive`)
    //    inside an external package resolve and emit canonical `@pkg/<pkg>/*` paths.
    let kit_src = "\
font \"UsedFont\"
  400 = \"fonts/used.ttf\"

font \"DeadFont\"
  400 = \"fonts/dead.ttf\"

export component Badge
  props
    active: boolean
  derive pic = active ? \"logos/a.png\" : \"logos/b.png\"
  view
    row gap=4
      image (active ? \"logos/a.png\" : \"logos/b.png\") width=16 height=16
      image pic width=16 height=16
      text \"Hi\" font-family=\"UsedFont\"

export component Extra
  view
    row
      image \"logos/dead.png\" width=16 height=16
      text \"Unused\" font-family=\"DeadFont\"
";
    let used_font = package_asset_path("acme/ui", "fonts/used.ttf");
    let dead_font = package_asset_path("acme/ui", "fonts/dead.ttf");
    let a_png = package_asset_path("acme/ui", "logos/a.png");
    let b_png = package_asset_path("acme/ui", "logos/b.png");
    let dead_png = package_asset_path("acme/ui", "logos/dead.png");
    let ui_mods = [ExternalModule {
        specifier: "acme/ui",
        aliases: &[],
        package: "acme/ui",
        internal_path: "main",
        public: true,
        text: kit_src,
    }];
    let ui_assets = [
        Asset { path: used_font.as_str(), kind: AssetKind::Font, bytes: 1024 },
        Asset { path: dead_font.as_str(), kind: AssetKind::Font, bytes: 1024 },
        Asset { path: a_png.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 256 },
        Asset { path: b_png.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 256 },
        Asset { path: dead_png.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 256 },
    ];
    let root_deps: &[&str] = &["acme/ui"];
    let ui_ext = ExternalPackages {
        prefixes: &["acme/ui"],
        modules: &[],
        package_modules: &ui_mods,
        direct_dependencies: &[("", root_deps)],
        assets: &ui_assets,
    };
    let app_src = "\
use Badge from \"acme/ui\"

routes nav
  home \"/\"

event client opened()

component App
  state active = true
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Badge(active=active)
";
    let checked = check_with_options(
        &[("main.pr", app_src)],
        CheckOptions { external: ui_ext, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("dynamic pkg image expr must check clean: {}", r.text(&[("main.pr", app_src)])));
    let plan = emit(&checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let emitted_assets: Vec<&str> = plan
        .tables()
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Font { path }
            | primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(emitted_assets.contains(&used_font.as_str()), "missing used font: {emitted_assets:?}");
    assert!(emitted_assets.contains(&a_png.as_str()), "missing a.png: {emitted_assets:?}");
    assert!(emitted_assets.contains(&b_png.as_str()), "missing b.png: {emitted_assets:?}");
    assert!(!emitted_assets.contains(&dead_font.as_str()), "dead component font must NOT be bundled: {emitted_assets:?}");
    assert!(!emitted_assets.contains(&dead_png.as_str()), "dead component image must NOT be bundled: {emitted_assets:?}");

    // 3. Theme-neutral UI package sees consuming app's effective theme (`theme from "base/theme"`).
    let base_theme = "export theme\n  ink = #112233\n";
    let neutral_ui = "export component Pill\n  view\n    text \"Ok\" color=\"ink\"\n";
    let mods_neutral = [
        ExternalModule {
            specifier: "base/theme",
            aliases: &[],
            package: "base/theme",
            internal_path: "main",
            public: true,
            text: base_theme,
        },
        ExternalModule {
            specifier: "neutral/ui",
            aliases: &[],
            package: "neutral/ui",
            internal_path: "main",
            public: true,
            text: neutral_ui,
        },
    ];
    let root_two: &[&str] = &["base/theme", "neutral/ui"];
    let ext_neutral = ExternalPackages {
        prefixes: &["base/theme", "neutral/ui"],
        modules: &[],
        package_modules: &mods_neutral,
        direct_dependencies: &[("", root_two)],
        assets: &[],
    };
    let app_neutral = "\
use Pill from \"neutral/ui\"

theme from \"base/theme\"
  ink = #445566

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
      Pill
";
    check_with_options(
        &[("main.pr", app_neutral)],
        CheckOptions { external: ext_neutral, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("theme-neutral UI lib must see consuming app theme: {r:#?}"));

    // 4. Derived library theme (`kit` overrides `ink` from `base`) preserves child override
    //    when consuming app only imports a component from `kit`.
    let derived_kit = "\
export theme from \"base/theme\"
  ink = #AA0000

export component Chip
  view
    text \"Chip\" color=\"ink\"
";
    let mods_derived = [
        ExternalModule {
            specifier: "base/theme",
            aliases: &[],
            package: "base/theme",
            internal_path: "main",
            public: true,
            text: base_theme,
        },
        ExternalModule {
            specifier: "derived/kit",
            aliases: &[],
            package: "derived/kit",
            internal_path: "main",
            public: true,
            text: derived_kit,
        },
    ];
    let root_d: &[&str] = &["derived/kit"];
    let d_base: &[&str] = &["base/theme"];
    let ext_derived = ExternalPackages {
        prefixes: &["base/theme", "derived/kit"],
        modules: &[],
        package_modules: &mods_derived,
        direct_dependencies: &[("", root_d), ("derived/kit", d_base)],
        assets: &[],
    };
    let app_derived = "\
use Chip from \"derived/kit\"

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
      Chip
";
    let derived_checked = check_with_options(
        &[("main.pr", app_derived)],
        CheckOptions { external: ext_derived, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("derived kit fallback must check clean: {r:#?}"));
    let ink_tok = derived_checked.tokens.iter().find(|t| t.name.text == "ink").expect("ink token");
    assert!(
        ink_tok.colors.light.eq_ignore_ascii_case("#AA0000"),
        "derived library override must win over base theme, got {:?}",
        ink_tok.colors
    );

    // 5a. `use theme from "./tokens"` where `tokens.pr` holds the app's only theme is allowed.
    let local_tokens = "export theme\n  ink = #111111\n";
    let local_main = "\
use theme from \"./tokens\"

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
    text \"Hi\" color=\"ink\"
";
    check_with_options(
        &[("main.pr", local_main), ("tokens.pr", local_tokens)],
        CheckOptions::default(),
        "main",
    )
    .unwrap_or_else(|r| panic!("use theme from local tokens.pr must succeed: {r:#?}"));

    // 5b. Two distinct `use theme from` imports in the same app refuse with `syntax.twice`.
    let mods_two = [
        ExternalModule {
            specifier: "t1",
            aliases: &[],
            package: "t1",
            internal_path: "main",
            public: true,
            text: "export theme\n  a = #111111\n",
        },
        ExternalModule {
            specifier: "t2",
            aliases: &[],
            package: "t2",
            internal_path: "main",
            public: true,
            text: "export theme\n  b = #222222\n",
        },
    ];
    let root_t12: &[&str] = &["t1", "t2"];
    let ext_two = ExternalPackages {
        prefixes: &["t1", "t2"],
        modules: &[],
        package_modules: &mods_two,
        direct_dependencies: &[("", root_t12)],
        assets: &[],
    };
    let two_theme_err = check_with_options(
        &[("main.pr", "use theme from \"t1\"\nuse theme from \"t2\"\ncomponent App\n")],
        CheckOptions { external: ext_two, ..CheckOptions::default() },
        "main",
    )
    .expect_err("importing two distinct themes must refuse");
    assert!(
        two_theme_err.refusals.iter().any(|r| r.id == "syntax.twice"),
        "expected syntax.twice for competing theme imports, got {two_theme_err:#?}"
    );

    // 6. Unexported private library token `secret_ink` never leaks into an app that
    //    declares its own unrelated `theme` (both in checker and in `Lowering::with_look`).
    let priv_lib = "\
theme
  secret_ink = #112233

export component PrivBadge
  view
    text \"Secret\" color=\"secret_ink\"
";
    let mods_priv = [ExternalModule {
        specifier: "priv/kit",
        aliases: &[],
        package: "priv/kit",
        internal_path: "main",
        public: true,
        text: priv_lib,
    }];
    let root_p: &[&str] = &["priv/kit"];
    let ext_priv = ExternalPackages {
        prefixes: &["priv/kit"],
        modules: &[],
        package_modules: &mods_priv,
        direct_dependencies: &[("", root_p)],
        assets: &[],
    };
    let leak_src = "\
use PrivBadge from \"priv/kit\"

theme
  app_ink = #000000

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
    column
      text \"Leak\" color=\"secret_ink\"
      PrivBadge
";
    let leak_err = check_with_options(
        &[("main.pr", leak_src)],
        CheckOptions { external: ext_priv, ..CheckOptions::default() },
        "main",
    )
    .expect_err("private library token must NOT leak into app with its own theme");
    assert!(
        leak_err.refusals.iter().any(|r| r.id == "style.value" || r.id == "enum.not_member"),
        "expected color refusal for leaked secret_ink, got {leak_err:#?}"
    );

    let ok_priv_app = "\
use PrivBadge from \"priv/kit\"

theme
  app_ink = #000000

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
    column
      text \"Clean\" color=\"app_ink\"
      PrivBadge
";
    let ok_priv_files = [("main.pr", ok_priv_app)];
    let ok_priv_checked = check_with_options(
        &ok_priv_files,
        CheckOptions { external: ext_priv, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("app with own theme + priv lib must check clean: {r:#?}"));
    let for_host = emit_for_host(&ok_priv_checked, &ok_priv_files, &HEADER).expect("emit_for_host");
    let lowering = Lowering::of(&for_host);
    let home_id = for_host
        .plan
        .tables()
        .components
        .iter()
        .enumerate()
        .find_map(|(i, c)| {
            (for_host.plan.tables().string(c.name) == Some("Home"))
                .then_some(primer_plan::ComponentId(i as u32))
        })
        .expect("Home id");
    assert!(
        lowering
            .with_look(ElementKey { component: home_id, element: 1 }, "color", "\"secret_ink\"")
            .is_err(),
        "Lowering::with_look must refuse private library token even when app has its own theme"
    );

    // 7. Round 2 regressions:
    // (a) Same-named private `ink` tokens in two separate imported packages never collide.
    let priv_a = "theme\n  ink = #110000\nexport component CompA\n  view\n    text \"A\" color=\"ink\"\n";
    let priv_b = "theme\n  ink = #000011\nexport component CompB\n  view\n    text \"B\" color=\"ink\"\n";
    let mods_ab = [
        ExternalModule {
            specifier: "pa",
            aliases: &[],
            package: "pa",
            internal_path: "main",
            public: true,
            text: priv_a,
        },
        ExternalModule {
            specifier: "pb",
            aliases: &[],
            package: "pb",
            internal_path: "main",
            public: true,
            text: priv_b,
        },
    ];
    let root_ab: &[&str] = &["pa", "pb"];
    let ext_ab = ExternalPackages {
        prefixes: &["pa", "pb"],
        modules: &[],
        package_modules: &mods_ab,
        direct_dependencies: &[("", root_ab)],
        assets: &[],
    };
    let app_ab = "\
use CompA from \"pa\"
use CompB from \"pb\"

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
    column
      CompA
      CompB
";
    check_with_options(
        &[("main.pr", app_ab)],
        CheckOptions { external: ext_ab, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("same-named private tokens in distinct packages must not collide: {r:#?}"));

    // (b) Public re-export `export use theme from "./tokens"` promotes private-module theme to public visibility.
    let reexp_mods = [
        ExternalModule {
            specifier: "rekit/tokens",
            aliases: &[],
            package: "rekit",
            internal_path: "tokens",
            public: false,
            text: "export theme\n  brand = #123456\n",
        },
        ExternalModule {
            specifier: "rekit",
            aliases: &[],
            package: "rekit",
            internal_path: "main",
            public: true,
            text: "export use theme from \"./tokens\"\nexport component Tag\n  view\n    text \"T\" color=\"brand\"\n",
        },
    ];
    let root_re: &[&str] = &["rekit"];
    let ext_re = ExternalPackages {
        prefixes: &["rekit"],
        modules: &[],
        package_modules: &reexp_mods,
        direct_dependencies: &[("", root_re)],
        assets: &[],
    };
    let app_re = "\
use Tag from \"rekit\"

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
    column
      text \"Uses re-exported token\" color=\"brand\"
      Tag
";
    check_with_options(
        &[("main.pr", app_re)],
        CheckOptions { external: ext_re, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("publicly re-exported theme from private module must be visible: {r:#?}"));

    // (c) Lowering::without_look succeeds when app has its own theme AND uses an imported style
    //     backed by a private library theme token (`secret_ink`).
    let style_priv_lib = "\
theme
  secret_ink = #112233

style Base
  padding = 12
  background-color = \"secret_ink\"

export style Card from Base
  border-radius = 8
";
    let style_priv_app = "\
use Card as Base from \"kit\"

theme
  app_ink = #000000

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
    column class=Base padding=20
      text \"Hi\" color=\"app_ink\"
";
    let sp_files = [("main.pr", style_priv_app)];
    let sp_checked = check_with_options(
        &sp_files,
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["kit"],
                package_modules: &[ExternalModule {
                    specifier: "kit",
                    aliases: &[],
                    package: "kit",
                    internal_path: "main",
                    public: true,
                    text: style_priv_lib,
                }],
                ..Default::default()
            },
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("app theme + private-token style must check clean: {r:#?}"));
    let sp_host = emit_for_host(&sp_checked, &sp_files, &HEADER).expect("emit_for_host");
    let sp_lowering = Lowering::of(&sp_host);
    let sp_home = sp_host
        .plan
        .tables()
        .components
        .iter()
        .enumerate()
        .find_map(|(i, c)| {
            (sp_host.plan.tables().string(c.name) == Some("Home"))
                .then_some(primer_plan::ComponentId(i as u32))
        })
        .expect("Home id");
    sp_lowering
        .without_look(ElementKey { component: sp_home, element: 0 }, "padding")
        .expect("without_look must succeed when app theme coexists with private-token imported style");
    assert!(
        sp_lowering
            .with_look(ElementKey { component: sp_home, element: 1 }, "color", "\"secret_ink\"")
            .is_err(),
        "with_look must still refuse private token even when styles are isolated"
    );

    // (d) Standalone `[lib]` self-imports respect explicit `library_exports` (`"." -> "tokens.pr"`).
    check_with_options(
        &[
            ("tokens.pr", "export theme\n  ink = #111111\n"),
            ("card.pr", "use theme from \"kit\"\nexport component Card\n  view\n    text \"Ok\" color=\"ink\"\n"),
        ],
        CheckOptions {
            library_package: Some("kit"),
            library_exports: Some(&[(".", "tokens.pr")]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("standalone [lib] must resolve self-imports through [exports]: {r:#?}"));

    // Explicit `library_exports` without `"."` must NOT fall back to `main.pr`.
    let no_dot = check_with_options(
        &[
            ("main.pr", "export style RootStyle\n  padding = 4\n"),
            ("ui.pr", "use RootStyle from \"kit\"\nexport component Card\n  view\n    box class=RootStyle\n"),
        ],
        CheckOptions {
            library_package: Some("kit"),
            library_exports: Some(&[("./ui", "ui.pr")]),
            ..CheckOptions::default()
        },
        "main",
    );
    assert!(
        no_dot.is_err(),
        "standalone [lib] with explicit [exports] lacking `.` must refuse bare `kit` self-import"
    );

    // Internal file stem (`kit/ui` -> `ui.pr`) takes precedence over a colliding `[exports]` alias (`./ui` -> `alt.pr`).
    check_with_options(
        &[
            ("ui.pr", "export style InternalOnly\n  padding = 6\n"),
            ("alt.pr", "export style AliasOnly\n  padding = 8\n"),
            ("consumer.pr", "use InternalOnly from \"kit/ui\"\nexport component C\n  view\n    box class=InternalOnly\n"),
        ],
        CheckOptions {
            library_package: Some("kit"),
            library_exports: Some(&[("./ui", "alt.pr")]),
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("internal file stem `kit/ui` must beat export alias `./ui -> alt.pr`: {r:#?}"));

    // (e) Package image expression cannot capture unrelated app-local assets (`local.png`),
    //     and indirect runtime/conditional expressions (`state pic = "a.png"`, `active ? pic : "c.png"`)
    //     remap package-relative paths cleanly.
    let pkg_expr_lib = "\
export component IndirectPics
  props
    active: boolean
    alt: boolean
  state rt_pic = \"logos/a.png\"
  derive derived_pic = alt ? \"logos/a.png\" : \"logos/b.png\"
  view
    row
      image (active ? derived_pic : \"logos/c.png\") width=16 height=16
      image (active ? rt_pic : \"https://example.com/fallback.png\") width=16 height=16
      image (active ? \"logos/a.png\" : \"local.png\") width=16 height=16
";
    let la = package_asset_path("acme/pic", "logos/a.png");
    let lb = package_asset_path("acme/pic", "logos/b.png");
    let lc = package_asset_path("acme/pic", "logos/c.png");
    let pic_mods = [ExternalModule {
        specifier: "acme/pic",
        aliases: &[],
        package: "acme/pic",
        internal_path: "main",
        public: true,
        text: pkg_expr_lib,
    }];
    let pic_assets = [
        Asset { path: la.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
        Asset { path: lb.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
        Asset { path: lc.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
    ];
    let app_local_assets = [
        Asset { path: "local.png", kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
    ];
    let root_pic: &[&str] = &["acme/pic"];
    let ext_pic = ExternalPackages {
        prefixes: &["acme/pic"],
        modules: &[],
        package_modules: &pic_mods,
        direct_dependencies: &[("", root_pic)],
        assets: &pic_assets,
    };
    let app_pic = "\
use IndirectPics from \"acme/pic\"

routes nav
  home \"/\"

event client opened()

component App
  state active = true
  state alt = false
  on opened
    open
  action open
    active = not active
    alt = not alt
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      IndirectPics(active=active, alt=alt)
";
    let pic_checked = check_with_options(
        &[("main.pr", app_pic)],
        CheckOptions { assets: &app_local_assets, external: ext_pic, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("indirect pkg image expressions must check clean: {r:#?}"));
    let pic_plan = emit(&pic_checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let pic_paths: Vec<&str> = pic_plan
        .tables()
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        pic_paths.contains(&la.as_str())
            && pic_paths.contains(&lb.as_str())
            && pic_paths.contains(&lc.as_str()),
        "expected all 3 package pictures bundled, got {pic_paths:?}"
    );
    assert!(
        !pic_paths.contains(&"local.png"),
        "package image expression must NOT capture app-local `local.png`: {pic_paths:?}"
    );
}

#[test]
fn package_prop_candidate_pictures_scoped_private_overrides_and_multi_pkg_lowering() {
    use primer_compile::lowering::Lowering;
    use primer_compile::map::ElementKey;
    use primer_compile::{Asset, AssetKind, ExternalModule, emit_for_host, package_asset_path};

    // 1. Package parent passing a package-relative picture string prop into a package
    //    child (`image (show ? pic : "https://...")`) resolves in package scope and never
    //    captures an app-local picture of the same name.
    let prop_pic_lib = "\
component ChildPic
  props
    show: boolean
    pic: string
  view
    image (show ? pic : \"https://example.com/fallback.png\") width=16 height=16

export component ParentPic
  props
    show: boolean
  view
    row
      ChildPic(show=show, pic=\"logos/a.png\")
      ChildPic(show=show, pic=\"local.png\")
";
    let pkg_a = package_asset_path("acme/proppic", "logos/a.png");
    let pp_mods = [ExternalModule {
        specifier: "acme/proppic",
        aliases: &[],
        package: "acme/proppic",
        internal_path: "main",
        public: true,
        text: prop_pic_lib,
    }];
    let pp_pkg_assets = [Asset {
        path: pkg_a.as_str(),
        kind: AssetKind::Picture { width: 16, height: 16 },
        bytes: 128,
    }];
    let pp_local_assets = [Asset {
        path: "local.png",
        kind: AssetKind::Picture { width: 16, height: 16 },
        bytes: 128,
    }];
    let pp_deps: &[&str] = &["acme/proppic"];
    let pp_ext = ExternalPackages {
        prefixes: &["acme/proppic"],
        modules: &[],
        package_modules: &pp_mods,
        direct_dependencies: &[("", pp_deps)],
        assets: &pp_pkg_assets,
    };
    let pp_app = "\
use ParentPic from \"acme/proppic\"

routes nav
  home \"/\"

event client go()

component App
  state show = true
  on go
    flip
  action flip
    show = not show
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      ParentPic(show=show)
";
    let pp_checked = check_with_options(
        &[("main.pr", pp_app)],
        CheckOptions { assets: &pp_local_assets, external: pp_ext, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("package prop-passed picture must check clean: {r:#?}"));
    let pp_plan = emit(&pp_checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let pp_paths: Vec<&str> = pp_plan
        .tables()
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        pp_paths.contains(&pkg_a.as_str()),
        "expected prop-passed package picture `{pkg_a}` to be bundled, got {pp_paths:?}"
    );
    assert!(
        !pp_paths.contains(&"local.png"),
        "prop-passed package picture must NOT capture app-local `local.png`: {pp_paths:?}"
    );

    // 1b. Forwarding app-supplied `pic="local.png"` through a library wrapper (`pic=pic`) AND
    //     passing an app-supplied projected record `Pic(path="local.png")` into a library child
    //     must preserve app asset ownership (never dropping `local.png` or selecting a same-named
    //     package picture).
    let fwd_lib = "\
export shape Pic
  path: string

component LeafPic
  props
    show: boolean
    pic: string
  view
    image (show ? pic : \"https://example.com/fallback.png\") width=16 height=16

export component FwdWrapper
  props
    show: boolean
    pic: string
  view
    row
      LeafPic(show=show, pic=pic)
      LeafPic(show=show, pic=\"logos/a.png\")

export component RecordPic
  props
    show: boolean
    rec: Pic
  view
    image (show ? rec.path : \"https://example.com/fallback.png\") width=16 height=16
";
    let fwd_pkg_a = package_asset_path("acme/fwd", "logos/a.png");
    let fwd_pkg_shadow = package_asset_path("acme/fwd", "shared.png");
    let fwd_mods = [ExternalModule {
        specifier: "acme/fwd",
        aliases: &[],
        package: "acme/fwd",
        internal_path: "main",
        public: true,
        text: fwd_lib,
    }];
    let fwd_pkg_assets = [
        Asset { path: fwd_pkg_a.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
        Asset { path: fwd_pkg_shadow.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
    ];
    let fwd_app_assets = [
        Asset { path: "app_fwd.png", kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
        Asset { path: "shared.png", kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 128 },
    ];
    let fwd_deps: &[&str] = &["acme/fwd"];
    let fwd_ext = ExternalPackages {
        prefixes: &["acme/fwd"],
        modules: &[],
        package_modules: &fwd_mods,
        direct_dependencies: &[("", fwd_deps)],
        assets: &fwd_pkg_assets,
    };
    let fwd_app = "\
use Pic, FwdWrapper, RecordPic from \"acme/fwd\"

routes nav
  home \"/\"

event client go()

component App
  state show = true
  on go
    flip
  action flip
    show = not show
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      FwdScreen(show=show)

component FwdScreen
  props
    show: boolean
  view
    column
      FwdWrapper(show=show, pic=\"app_fwd.png\")
      RecordPic(show=show, rec=Pic(path=\"shared.png\"))
";
    let fwd_checked = check_with_options(
        &[("main.pr", fwd_app)],
        CheckOptions { assets: &fwd_app_assets, external: fwd_ext, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("forwarded & projected app picture props must check clean: {r:#?}"));
    let fwd_plan = emit(&fwd_checked, &HEADER).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let fwd_paths: Vec<&str> = fwd_plan
        .tables()
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        fwd_paths.contains(&"app_fwd.png")
            && fwd_paths.contains(&"shared.png")
            && fwd_paths.contains(&fwd_pkg_a.as_str()),
        "expected forwarded app_fwd.png, projected app shared.png, and pkg logos/a.png; got {fwd_paths:?}"
    );
    assert!(
        !fwd_paths.contains(&fwd_pkg_shadow.as_str()),
        "app-supplied Pic(path=\"shared.png\") must NOT select package-local shared.png: {fwd_paths:?}"
    );

    // 2. Scoped private token override precedence AND multi-package private-token lowering isolation:
    //    - `pa` has private `ink = #110000` and `export style StyleA` (`color = "ink"`)
    //    - `pb` has private `ink = #000011` and `export style StyleB` (`color = "ink"`)
    //    - `pubkit` exports public `theme` (`ink = #222222`, `surface = #EEEEEE`)
    //    - App file has `export component Home` + unexported `theme from "pubkit"` overriding `ink = #AA0000`
    let pa_src = "\
theme
  ink = #110000

export style StyleA
  color = \"ink\"
  padding = 8
";
    let pb_src = "\
theme
  ink = #000011

export style StyleB
  color = \"ink\"
  padding = 8
";
    let pubkit_src = "\
export theme
  ink = #222222
  surface = #EEEEEE

export style PubStyle
  color = \"ink\"
  padding = 8
";
    let multi_app = "\
use StyleA from \"pa\"
use StyleB from \"pb\"
use PubStyle from \"pubkit\"

theme from \"pubkit\"
  ink = #AA0000

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Home

export component Home
  view
    column background-color=\"surface\"
      text \"A\" class=StyleA padding=12
      text \"B\" class=StyleB padding=12
      text \"P\" class=PubStyle padding=12
      text \"Local\" color=\"ink\" padding=12
";
    let multi_files = [("main.pr", multi_app)];
    let multi_mods = [
        ExternalModule {
            specifier: "pa",
            aliases: &[],
            package: "pa",
            internal_path: "main",
            public: true,
            text: pa_src,
        },
        ExternalModule {
            specifier: "pb",
            aliases: &[],
            package: "pb",
            internal_path: "main",
            public: true,
            text: pb_src,
        },
        ExternalModule {
            specifier: "pubkit",
            aliases: &[],
            package: "pubkit",
            internal_path: "main",
            public: true,
            text: pubkit_src,
        },
    ];
    let multi_deps: &[&str] = &["pa", "pb", "pubkit"];
    let multi_checked = check_with_options(
        &multi_files,
        CheckOptions {
            external: ExternalPackages {
                prefixes: &["pa", "pb", "pubkit"],
                modules: &[],
                package_modules: &multi_mods,
                direct_dependencies: &[("", multi_deps)],
                assets: &[],
            },
            ..CheckOptions::default()
        },
        "main",
    )
    .unwrap_or_else(|r| panic!("multi-scope private theme + styles must check clean: {r:#?}"));
    let multi_host = emit_for_host(&multi_checked, &multi_files, &HEADER).expect("emit_for_host");
    let multi_lowering = Lowering::of(&multi_host);
    let home_id = multi_host
        .plan
        .tables()
        .components
        .iter()
        .enumerate()
        .find_map(|(i, c)| {
            (multi_host.plan.tables().string(c.name) == Some("Home"))
                .then_some(primer_plan::ComponentId(i as u32))
        })
        .expect("Home id");

    let extract_text_color = |rows: &[primer_compile::lowering::ElementObjectRow]| -> Option<u32> {
        for obj in rows {
            for c in &obj.constants {
                if let primer_compile::lowering::EngineValue::Color(rgba) = c.value {
                    return Some(rgba);
                }
            }
        }
        None
    };

    // Element 1 = text "A" (StyleA -> pa private #110000 -> 0xFF110000)
    // Element 2 = text "B" (StyleB -> pb private #000011 -> 0xFF000011)
    // Element 3 = text "P" (PubStyle -> pubkit public #222222 -> 0xFF222222)
    // Element 4 = text "Local" (file-private override #AA0000 -> 0xFFAA0000)
    for (el_idx, expected_color, label) in [
        (1u32, 0xFF110000u32, "StyleA (pa private ink)"),
        (2u32, 0xFF000011u32, "StyleB (pb private ink)"),
        (3u32, 0xFF222222u32, "PubStyle (pubkit public ink)"),
        (4u32, 0xFFAA0000u32, "Local (app file private override ink)"),
    ] {
        let updated = multi_lowering
            .without_look(ElementKey { component: home_id, element: el_idx }, "padding")
            .unwrap_or_else(|r| panic!("without_look on {label} must succeed: {r:#?}"));
        let (_, rows) = updated
            .iter()
            .find(|(k, _)| k.element == el_idx)
            .unwrap_or_else(|| panic!("missing updated rows for {label}"));
        assert_eq!(
            extract_text_color(rows),
            Some(expected_color),
            "{label} lost its scoped color after without_look: {rows:#?}"
        );
    }
}
