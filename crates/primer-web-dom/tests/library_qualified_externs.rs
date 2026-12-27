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
