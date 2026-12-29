//! Verifies that `primer-web-dom` emits canonical `{ library, side }` metadata
//! on every `res(...)`, `mut.send(...)`, and `host.onSend(...)` call (`UNIV-8656`).

use primer_compile::{ExternalPackages, Header, check_in_with_packages, emit};
use primer_web_dom::compile_plan;

#[test]
fn emits_library_and_side_metadata_for_builtin_external_and_local_externs() {
    let acme = "\
shape Offer
  label: string

source product(sku: string): Offer  needs client
send open_link(url: string)  needs client
";
    let main = "\
use Offer, product, open_link from \"acme/billing\"
use Purchase, restore from \"nux/store\"
use track from \"nuxie/person\"

send custom_ping(code: string)  needs client

event client started()

component App
  resource offer = product(sku=\"pro\")
  mutation bought: Purchase
  on started
    run
  action run
    open_link(url=\"https://acme.example\")
    custom_ping(code=\"ok\")
    track(name=\"viewed\")
    send bought = restore()
    exit
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/billing", acme)],
        ..Default::default()
    };
    let checked = check_in_with_packages(
        &[("main.pr", main)],
        &[],
        &[],
        &[],
        external,
        "main",
    )
    .unwrap_or_else(|r| panic!("should check clean: {r:#?}"));
    let header = Header { app: "app", experience: "web_meta", version: 1 };
    let plan = emit(&checked, &header).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let bundle = compile_plan(&plan).expect("web dom compile");
    let js = &bundle.module_js;

    assert!(
        js.contains("source: \"product\", library: \"acme/billing\", side: \"client\""),
        "expected acme/billing client source metadata:\n{js}"
    );
    assert!(
        js.contains("host.onSend?.(\"open_link\", _args, { library: \"acme/billing\", side: \"client\" })"),
        "expected acme/billing client send metadata:\n{js}"
    );
    assert!(
        js.contains("host.onSend?.(\"custom_ping\", _args, { library: null, side: \"client\" })"),
        "expected local client send metadata:\n{js}"
    );
    assert!(
        js.contains("host.onSend?.(\"track\", _args, { library: \"nuxie/person\", side: \"server\" })"),
        "expected nuxie/person server send metadata:\n{js}"
    );
    assert!(
        js.contains(".send(\"restore\", _args, { library: \"nux/store\", side: \"client\" })"),
        "expected nux/store client mutation metadata:\n{js}"
    );
}

#[test]
fn store_purchase_single_product_arg_compiles_and_checkout_is_refused() {
    let main = "\
use Product, Purchase, product, purchase from \"nux/store\"

event client started()

component Paywall
  resource annual = product(ios=\"pro.yearly\", android=\"pro.yearly\", web=\"price_yearly\")
  mutation buy: Purchase
  on started
    buy_now
  action buy_now
    send buy = purchase(product=annual)
    exit
";
    let checked = check_in_with_packages(
        &[("main.pr", main)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .unwrap_or_else(|r| panic!("single-arg purchase should check clean: {r:#?}"));
    let header = Header { app: "app", experience: "store_purchase", version: 1 };
    let plan = emit(&checked, &header).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let bundle = compile_plan(&plan).expect("web dom compile");
    let js = &bundle.module_js;
    assert!(
        js.contains(".send(\"purchase\", _args, { library: \"nux/store\", side: \"client\" })"),
        "expected nux/store purchase send metadata:\n{js}"
    );

    let legacy_checkout = "\
use Product, Purchase, product, purchase from \"nux/store\"

event client started()

component Paywall
  resource annual = product(ios=\"pro.yearly\", web=\"price_yearly\")
  mutation buy: Purchase
  on started
    buy_now
  action buy_now
    send buy = purchase(product=annual, checkout=\"native\")
    exit
";
    let refused = check_in_with_packages(
        &[("main.pr", legacy_checkout)],
        &[],
        &[],
        &[],
        ExternalPackages::default(),
        "main",
    )
    .expect_err("removed checkout= parameter must be refused");
    assert!(
        !refused.refusals.is_empty(),
        "expected refusal for removed checkout= parameter"
    );
}

#[test]
fn ui_library_theme_font_and_picture_compile_to_web_dom_with_pkg_assets() {
    use primer_compile::{Asset, AssetKind, CheckOptions, ExternalModule, check_with_options, package_asset_path};

    let brand_pr = "\
export theme
  primary = \"light-dark(#2563EB, #60A5FA)\"
  surface = \"light-dark(#FFFFFF, #111827)\"

font \"BrandSans\"
  400 = \"fonts/Brand.ttf\"

export component BrandBadge
  props
    label: string
  view
    row background-color=\"primary\" padding=8 gap=6 align-items=\"center\"
      image \"logos/mark.png\" width=16 height=16
      text label font-family=\"BrandSans\" color=\"surface\"
";
    let main = "\
use BrandBadge from \"acme/kit\"

theme from \"acme/kit\"
  primary = #7C3AED

routes nav
  home \"/\" surface=\"web\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column background-color=\"surface\" padding=16
      BrandBadge(label=\"Pro\")
";
    let font_path = package_asset_path("acme/kit", "fonts/Brand.ttf");
    let logo_path = package_asset_path("acme/kit", "logos/mark.png");
    let pkg_modules = [ExternalModule {
        specifier: "acme/kit",
        aliases: &[],
        package: "acme/kit",
        internal_path: "brand",
        public: true,
        text: brand_pr,
    }];
    let pkg_assets = [
        Asset { path: font_path.as_str(), kind: AssetKind::Font, bytes: 1024 },
        Asset { path: logo_path.as_str(), kind: AssetKind::Picture { width: 16, height: 16 }, bytes: 256 },
    ];
    let root_deps: &[&str] = &["acme/kit"];
    let external = ExternalPackages {
        prefixes: &["acme/kit"],
        modules: &[],
        package_modules: &pkg_modules,
        direct_dependencies: &[("", root_deps)],
        assets: &pkg_assets,
    };
    let checked = check_with_options(
        &[("main.pr", main)],
        CheckOptions { external, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("UI lib web app should check clean: {r:#?}"));
    let header = Header { app: "app", experience: "ui_lib_web", version: 1 };
    let plan = emit(&checked, &header).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let bundle = compile_plan(&plan).expect("web dom compile succeeds for UI [lib]");
    assert!(
        bundle.manifest.packaged_fonts.iter().any(|f| f.path == font_path),
        "expected packaged font `{font_path}` in Web DOM bundle: {:?}",
        bundle.manifest.packaged_fonts
    );
    assert!(
        bundle.module_js.contains(logo_path.as_str()),
        "expected package picture `{logo_path}` in emitted Web DOM module:\n{}",
        bundle.module_js
    );

    // Multi-choice package image expression (`image (active ? "logos/a.png" : "logos/b.png")`)
    // AND runtime package image expression (`state rt = "logos/c.png"; image (active ? rt : "https://...")`)
    // must register all canonical assets and preserve boolean hidden-binding negation (`!(`) in Web DOM.
    let dynamic_lib = "\
export component SwitchLogo
  props
    active: boolean
  state rt_pic = \"logos/c.png\"
  view
    row
      image (active ? \"logos/a.png\" : \"logos/b.png\") width=24 height=24
      image (active ? rt_pic : \"https://example.com/fallback.png\") width=24 height=24
";
    let dynamic_main = "\
use SwitchLogo from \"acme/dyn\"

routes nav
  home \"/\" surface=\"web\"

event client started()

component App
  state active = true
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      SwitchLogo(active=active)
";
    let a_path = package_asset_path("acme/dyn", "logos/a.png");
    let b_path = package_asset_path("acme/dyn", "logos/b.png");
    let c_path = package_asset_path("acme/dyn", "logos/c.png");
    let dyn_mods = [ExternalModule {
        specifier: "acme/dyn",
        aliases: &[],
        package: "acme/dyn",
        internal_path: "main",
        public: true,
        text: dynamic_lib,
    }];
    let dyn_assets = [
        Asset { path: a_path.as_str(), kind: AssetKind::Picture { width: 24, height: 24 }, bytes: 256 },
        Asset { path: b_path.as_str(), kind: AssetKind::Picture { width: 24, height: 24 }, bytes: 256 },
        Asset { path: c_path.as_str(), kind: AssetKind::Picture { width: 24, height: 24 }, bytes: 256 },
    ];
    let dyn_deps: &[&str] = &["acme/dyn"];
    let dyn_ext = ExternalPackages {
        prefixes: &["acme/dyn"],
        modules: &[],
        package_modules: &dyn_mods,
        direct_dependencies: &[("", dyn_deps)],
        assets: &dyn_assets,
    };
    let dyn_checked = check_with_options(
        &[("main.pr", dynamic_main)],
        CheckOptions { external: dyn_ext, ..CheckOptions::default() },
        "main",
    )
    .unwrap_or_else(|r| panic!("dynamic pkg image web app should check clean: {r:#?}"));
    let dyn_plan = emit(&dyn_checked, &header).unwrap_or_else(|r| panic!("emit failed: {r:#?}"));
    let dyn_bundle = compile_plan(&dyn_plan).expect("web dom compile succeeds for multi-choice + runtime pkg image");
    assert!(
        dyn_bundle.manifest.assets.iter().any(|a| a == &a_path)
            && dyn_bundle.manifest.assets.iter().any(|a| a == &b_path)
            && dyn_bundle.manifest.assets.iter().any(|a| a == &c_path),
        "Web DOM manifest must include BOTH choice assets AND runtime-bound asset: {:?}",
        dyn_bundle.manifest.assets
    );
    assert!(
        dyn_bundle.module_js.contains(a_path.as_str())
            && dyn_bundle.module_js.contains(b_path.as_str())
            && dyn_bundle.module_js.contains("src: () =>")
            && dyn_bundle.module_js.contains("(!(")
            && !dyn_bundle.module_js.contains("!== 3"),
        "Web DOM module must preserve dynamic src selector with boolean hidden negation (`!(`):\n{}",
        dyn_bundle.module_js
    );
}

#[test]
fn named_slots_and_fallbacks_compile_to_web_dom() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component PlanCard
  slot leading
  slot badge
  view
    column
      children leading
        text "FallbackLead"
      children badge

component Home
  view
    column
      PlanCard
        slot leading
          text "CustomLead"
        slot badge
          text "Save 40%"
      PlanCard
"##;
    let files = [("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main").expect("check named slots");
    let header = Header { app: "test-app", experience: "test-exp", version: 1 };
    let plan = emit(&checked, &header).expect("emit");
    let bundle = compile_plan(&plan).expect("web dom compile");
    assert!(
        bundle.module_js.contains("CustomLead")
            && bundle.module_js.contains("Save 40%")
            && bundle.module_js.contains("FallbackLead"),
        "expected named slot and fallback text in module_js:\n{}",
        bundle.module_js
    );
}

#[test]
fn has_slot_folds_cleanly_in_web_dom() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component BadgeCard
  slot badge
  view
    column
      if has_slot(badge)
        children badge
      else
        text "NoBadgeFallback"

component Home
  view
    column
      BadgeCard
        slot badge
          text "LiveBadge"
      BadgeCard
"##;
    let files = [("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main").expect("check has_slot web dom");
    let header = Header { app: "test-app", experience: "test-exp", version: 1 };
    let plan = emit(&checked, &header).expect("emit");
    let bundle = compile_plan(&plan).expect("web dom compile");
    assert!(
        bundle.module_js.contains("LiveBadge") && bundle.module_js.contains("NoBadgeFallback"),
        "expected folded has_slot outputs in module_js:\n{}",
        bundle.module_js
    );
}

#[test]
fn instance_overrides_compile_to_web_dom() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  view
    column background-color=#111111 border-radius=8
      text "DefaultLabel" id="label" color=#AAAAAA

component Home
  view
    column
      Card border-radius=20
        override "label"
          text "OverriddenLabel"
          color=#FFFFFF
      Card
"##;
    let files = [("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main").expect("check overrides web dom");
    let header = Header { app: "test-app", experience: "test-exp", version: 1 };
    let plan = emit(&checked, &header).expect("emit");
    let bundle = compile_plan(&plan).expect("web dom compile");
    assert!(
        bundle.module_js.contains("OverriddenLabel") && bundle.module_js.contains("DefaultLabel"),
        "expected both overridden and default label outputs in module_js:\n{}",
        bundle.module_js
    );
}

