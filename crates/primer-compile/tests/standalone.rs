#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{
    CatalogSpec, CheckOptions, ExternalPackages, Header, check, check_with_options,
    emit_with_server,
};
use primer_plan::Place;

const HEADER: Header<'static> = Header { app: "app", experience: "standalone", version: 1 };

fn standalone_opts<'a>() -> CheckOptions<'a> {
    CheckOptions { catalog: CatalogSpec::STANDALONE, ..CheckOptions::default() }
}

#[test]
fn standalone_refuses_all_nuxie_platform_libraries_without_cascades() {
    let cases = [
        (
            "nuxie/person",
            "\
use track from \"nuxie/person\"

event client started()

component App
  on started
    go
  action go
    track(name=\"opened\")
    exit
",
        ),
        (
            "nuxie/experiments",
            "\
use assigned from \"nuxie/experiments\"

event client started()

component App
  resource variant: enum<\"control\", \"treatment\"> = assigned(\"paywall_v1\")
  on started
    go
  action go
    exit
",
        ),
        (
            "nuxie/segments",
            "\
use in_segment from \"nuxie/segments\"

event client started()

component App
  resource vip = in_segment(\"vip\")
  on started
    go
  action go
    exit
",
        ),
        (
            "nuxie/responses",
            "\
use submit from \"nuxie/responses\"

shape Survey
  answer: string

event client started()

component App
  on started
    go
  action go
    let answers = Survey(answer=\"focus\")
    submit(answers)
    exit
",
        ),
        (
            "nuxie/records",
            "\
use publicRecords, customerRecord from \"nuxie/records\"

shape CampaignCard
  headline: string

shape Wrapped2026
  total_workouts: number

event client started()

component App
  resource campaigns: CampaignCard[] = publicRecords(\"campaigns\")
  resource wrapped: option<Wrapped2026> = customerRecord(\"wrapped_2026\", \"2026\")
  on started
    go
  action go
    exit
",
        ),
        (
            "nuxie/realtime",
            "\
use watchTopic from \"nuxie/realtime\"

event client started()

component App
  resource live_tick = watchTopic(\"support\", \"inbox\")
  on started
    go
  action go
    exit
",
        ),
        (
            "nuxie/messages",
            "\
use push from \"nuxie/messages\"

event client started()

component App
  on started
    go
  action go
    push(\"welcome\")
    exit
",
        ),
        (
            "nuxie/media",
            "\
use picture, Picture from \"nuxie/media\"

event client started()

component App
  on started
    go
  action go
    exit
",
        ),
    ];

    for (lib, src) in cases {
        if let Err(err) = check(&[("main.pr", src)], "main") {
            panic!("{lib} must compile cleanly in Nuxie mode: {}", err.text(&[("main.pr", src)]));
        }
        let refused = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
            .expect_err(&format!("{lib} must be refused in standalone mode"));
        let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
        assert_eq!(
            ids,
            vec!["standalone.platform_library"],
            "expected only standalone.platform_library without cascades for {lib}, got: {}",
            refused.text(&[("main.pr", src)])
        );
    }
}

#[test]
fn standalone_refuses_nuxie_platform_library_imported_by_external_package() {
    let main = "\
use helper from \"acme/tools\"

event client started()

component App
  on started
    go
  action go
    exit
";
    let ext = "\
use track from \"nuxie/person\"

fn helper(n: number): number = n + 1
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/tools", ext)],
        ..Default::default()
    };
    let refused = check_with_options(
        &[("main.pr", main)],
        CheckOptions { external, catalog: CatalogSpec::STANDALONE, ..CheckOptions::default() },
        "main",
    )
    .expect_err("external library importing nuxie/* must be refused in standalone mode");
    let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec!["standalone.platform_library"]);
    assert_eq!(refused.refusals[0].file, "acme/tools");
}

#[test]
fn standalone_refuses_every_server_declaration_kind_without_cascades() {
    let cases = [
        (
            "source server",
            "\
source price(id: string): number  needs server

event client started()

component App
  resource amount = price(id=\"pro\")
  on started
    go
  action go
    exit
",
        ),
        (
            "send server",
            "\
send notify(id: string)  needs server

event client started()

component App
  on started
    go
  action go
    notify(id=\"u1\")
    exit
",
        ),
        (
            "resource server",
            "\
resource tier: string  needs server

event client started()

component App
  state seen = \"\"
  on started
    go
  action go
    seen = tier
    exit
",
        ),
        (
            "event server",
            "\
event server webhook_fired()

component App
  state count = 0
  on webhook_fired
    bump
  action bump
    count = count + 1
",
        ),
        (
            "send server steps",
            "\
send inner(x: string)  needs server

send outer(x: string)  needs server
  inner(x=x)

event client started()

component App
  on started
    go
  action go
    outer(x=\"ok\")
    exit
",
        ),
    ];

    for (label, src) in cases {
        assert!(
            check(&[("main.pr", src)], "main").is_ok(),
            "{label} must compile cleanly in Nuxie mode"
        );
        let refused = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
            .expect_err(&format!("{label} must be refused in standalone mode"));
        assert!(
            !refused.refusals.is_empty(),
            "{label} must produce standalone.server_declaration"
        );
        assert!(
            refused.refusals.iter().all(|r| r.id == "standalone.server_declaration"),
            "expected only standalone.server_declaration for {label}, got: {}",
            refused.text(&[("main.pr", src)])
        );
    }
}

#[test]
fn standalone_refuses_top_level_goal() {
    let src = "\
goal \"completed\" within 14d

event client started()

component App
  on started
    go
  action go
    exit
";
    assert!(check(&[("main.pr", src)], "main").is_ok());
    let refused = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
        .expect_err("goal must be refused in standalone mode");
    let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec!["standalone.goal_requires_platform"]);
}

#[test]
fn standalone_refuses_away_and_cloud_tasks_but_allows_pure_and_ui_tasks() {
    let away_cases = [
        (
            "not app.open",
            "\
use app from \"nux/app\"

event client started()

component App
  state done = false
  on started
    noop
  task away_job  when not app.open
    change(finish)
  action noop
    done = false
  action finish
    done = true
",
        ),
        (
            "explicit needs server",
            "\
event client started()

component App
  state armed = false
  state done = false
  on started
    arm
  task cloud_job  when armed  needs server
    after(1h, finish)
  action arm
    armed = true
  action finish
    done = true
",
        ),
    ];

    for (label, src) in away_cases {
        assert!(
            check(&[("main.pr", src)], "main").is_ok(),
            "{label} must compile cleanly in Nuxie mode"
        );
        let refused = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
            .expect_err(&format!("{label} must be refused in standalone mode"));
        let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
        assert_eq!(
            ids,
            vec!["standalone.server_only_task"],
            "expected standalone.server_only_task for {label}, got: {}",
            refused.text(&[("main.pr", src)])
        );
    }

    // Pure state/clock timers and foreground `needs ui` tasks compile cleanly in standalone mode.
    let portable_cases = [
        (
            "pure after timer",
            "\
event client started()

component App
  state armed = false  persist
  state done = false  persist
  on started
    arm
  task follow_up  when armed
    after(1h, finish)
  action arm
    armed = true
  action finish
    done = true
",
        ),
        (
            "pure every timer",
            "\
event client started()

component App
  state running = false  persist
  state ticks = 0  persist
  on started
    start
  task heartbeat  when running
    every(10m, tick)
  action start
    running = true
  action tick
    ticks = ticks + 1
",
        ),
        (
            "foreground needs ui timer",
            "\
event client started()

component App
  state armed = false  persist
  state done = false  persist
  on started
    arm
  task in_app_timer  when armed  needs ui
    after(2s, finish)
  action arm
    armed = true
  action finish
    done = true
",
        ),
    ];
    for (label, src) in portable_cases {
        let checked = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
            .unwrap_or_else(|e| panic!("{label} must compile in standalone mode: {}", e.text(&[("main.pr", src)])));
        assert!(!checked.needs_server, "{label} must not need server");
        let (plan, server, _) = emit_with_server(&checked, &HEADER).expect("emit succeeds");
        assert!(server.is_none(), "{label} must emit no server bytecode");
        assert!(plan.tables().entries.iter().all(|e| e.starts == Place::Client));
    }
}

#[test]
fn standalone_lacks_does_not_suggest_nuxie_cloud_libraries() {
    let src = "\
event client started()

component App
  on started
    go
  action go
    track(name=\"opened\")
    exit
";
    // In Nuxie mode, missing `track` offers `use.missing` pointing at `nuxie/person`.
    let nuxie_refused = check(&[("main.pr", src)], "main").expect_err("undeclared track refused");
    assert_eq!(nuxie_refused.refusals[0].id, "use.missing");

    // In standalone mode, `nuxie/person` is unavailable so the compiler must NOT suggest
    // an invalid `use track from "nuxie/person"` edit.
    let standalone_refused = check_with_options(&[("main.pr", src)], standalone_opts(), "main")
        .expect_err("undeclared track refused in standalone");
    assert_ne!(standalone_refused.refusals[0].id, "use.missing");
    assert!(
        !standalone_refused.text(&[("main.pr", src)]).contains("nuxie/person"),
        "standalone error must not suggest nuxie/person: {}",
        standalone_refused.text(&[("main.pr", src)])
    );
}

#[test]
fn standalone_allows_nux_stdlib_local_client_decls_external_libs_and_persist() {
    let main = "\
use device, open_link from \"nux/app\"
use Product, Purchase, product, purchase from \"nux/store\"
use Profile, save_profile from \"acme/account\"

routes nav
  home \"/\"

resource initial_name: string  needs client
event client started()
send done_hook(label: string)  needs client

component App
  state step = 0  persist
  state armed = false
  resource annual = product(ios=\"annual\")
  mutation bought: Purchase  then on_bought

  on started
    open

  task finish_soon  when armed  needs ui
    after(5s, complete)

  action open
    armed = true
    nav = push(nav, path(\"home\"))

  action buy
    send bought = purchase(annual)

  action on_bought
    step = step + 1
    save_profile(profile=Profile(name=initial_name))
    done_hook(label=device.platform)

  action complete
    open_link(\"https://example.com\")
    exit

  view
    for e in stack(nav) key=e.id
      Home buy=buy

component Home
  props
    buy: action
  view
    column
      button id=\"buy\" press=buy
        text \"Buy\"
";
    let acme_account = "\
shape Profile
  name: string

send save_profile(profile: Profile)  needs client
";
    let external = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/account", acme_account)],
        ..Default::default()
    };
    let checked = check_with_options(
        &[("main.pr", main)],
        CheckOptions { external, catalog: CatalogSpec::STANDALONE, ..CheckOptions::default() },
        "main",
    )
    .expect("client-only program with nux/* + external package + persist + here task must pass standalone");

    assert!(!checked.needs_server);
    assert!(checked.goal.is_none());

    let (plan, server, _) = emit_with_server(&checked, &HEADER).expect("emit succeeds");
    assert!(server.is_none(), "standalone plan must emit zero server bytecode");
    let tables = plan.tables();
    assert!(tables.externs.iter().all(|row| row.place == Place::Client));
    assert!(tables.resources.iter().all(|row| row.from == Place::Client));
    assert!(tables.entries.iter().all(|row| row.starts == Place::Client));
    assert!(tables.facts.iter().all(|row| row.call.is_none()));
}
