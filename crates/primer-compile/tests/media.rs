//! Publish-time still picture generation through `nuxie/media` (UNIV-7391).
//!
//! Oracles:
//! - `image lake.address` with a `ResolvedMedia` entry compiles to the exact
//!   same `Scene` (`assets` and `objects`) as `image "assets/hero.png"` with
//!   the same path and pixel dimensions.
//! - Publish-time media chains emit no `ReadRow`, no `ExternRow`, and no
//!   server program.
//! - Changing an upstream step's chosen result changes a downstream step's
//!   canonical `recipe` hash.
//! - Runtime inputs beneath `source server` or `resource` are refused with
//!   `media.runtime_input`, teaching the `send server` + `mutation` form.
//! - Passing a `Picture` value to `image` is refused with `image.source`,
//!   telling the author to write `image <name>.address`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{
    Asset, AssetKind, Header, MediaWhen, ResolvedMedia, check_in, check_in_with_media,
    check_with_work_in_media, emit_for_host, format_media_summary,
};

const HEADER: Header<'static> = Header { app: "app", experience: "media", version: 1 };

const FIXTURE: [(&str, &str); 4] = [
    ("main.pr", include_str!("../fixtures/media-picture/main.pr")),
    ("media.pr", include_str!("../fixtures/media-picture/media.pr")),
    ("welcome.pr", include_str!("../fixtures/media-picture/welcome.pr")),
    ("main.test.pr", include_str!("../fixtures/media-picture/main.test.pr")),
];

#[test]
fn resolved_media_compiles_to_the_same_scene_as_a_folder_picture() {
    let generated_source = "\
use picture from \"nuxie/media\"

routes nav
  home \"/\"

event client opened()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake at dawn\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(hero=lake.address)

component Page
  props
    hero: string

  view
    column
      image hero id=\"hero\" width=320 height=180 fit=\"cover\"
";
    let local_source = "\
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
      Page

component Page
  view
    column
      image \"assets/hero.png\" id=\"hero\" width=320 height=180 fit=\"cover\"
";
    let gen_files = [("main.pr", generated_source)];
    let discovered = check_in_with_media(&gen_files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&gen_files)));
    assert_eq!(discovered.media_steps.len(), 1);
    let step = &discovered.media_steps[0];
    assert_eq!(step.key, "lake");
    assert_eq!(step.model, "xai/grok-imagine-image-2.0");
    assert_eq!(step.prompt.as_deref(), Some("a quiet lake at dawn"));
    assert_eq!(step.address, "media/lake");
    assert_eq!(step.width, 0);
    assert_eq!(step.height, 0);
    assert_eq!(step.chosen, None);

    let chosen = format!("sha256:{}", "a".repeat(64));
    let resolved = [ResolvedMedia {
        recipe: &step.recipe,
        chosen: &chosen,
        path: "assets/hero.png",
        width: 640,
        height: 360,
        bytes: 4096,
        duration_ms: 0,
        poster: None,
    }];
    let gen_checked = check_in_with_media(&gen_files, &[], &[], &resolved, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&gen_files)));
    let gen_host = emit_for_host(&gen_checked, &gen_files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&gen_files)));

    let local_files = [("main.pr", local_source)];
    let local_assets = [Asset {
        path: "assets/hero.png",
        kind: AssetKind::Picture { width: 640, height: 360 },
        bytes: 4096,
    }];
    let local_checked = check_in(&local_files, &local_assets, &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&local_files)));
    let local_host = emit_for_host(&local_checked, &local_files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&local_files)));

    // Same picture asset and same encoded scene bytes as a folder file.
    assert_eq!(gen_host.scene.assets, local_host.scene.assets);
    assert_eq!(gen_host.scene.file, local_host.scene.file);

    // No runtime ReadRow, no ExternRow, and no server program for publish-time media.
    assert!(gen_host.plan.tables().reads.is_empty());
    assert!(gen_host.plan.tables().externs.is_empty());
    assert!(gen_host.server.is_none());
}

#[test]
fn source_server_chain_evaluates_inputs_and_omits_server_program() {
    let checked = check_in_with_media(&FIXTURE, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&FIXTURE)));
    assert_eq!(checked.media_steps.len(), 1);
    let step = &checked.media_steps[0];
    assert_eq!(step.key, "lake/still");
    assert_eq!(step.resource, "lake");
    assert_eq!(step.step.as_deref(), Some("still"));
    assert_eq!(step.file, "media");
    assert_eq!(step.model, "xai/grok-imagine-image-2.0");
    assert_eq!(
        step.prompt.as_deref(),
        Some("a quiet lake at dawn, crisp morning mist, soft natural light")
    );
    assert_eq!(step.settings.len(), 1);
    assert_eq!(step.address, "media/lake/still");

    assert_eq!(checked.media_summary.len(), 1);
    let row = &checked.media_summary[0];
    assert_eq!(row.owner, "lake");
    assert_eq!(row.when, MediaWhen::Asset);
    assert_eq!(row.pictures, 1);
    let table = format_media_summary(&checked.media_summary);
    assert!(table.starts_with("media\n"), "{table}");
    assert!(table.contains("lake") && table.contains("asset") && table.contains("1 picture"), "{table}");

    let host = emit_for_host(&checked, &FIXTURE, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&FIXTURE)));
    assert!(host.plan.tables().reads.is_empty());
    assert!(host.plan.tables().externs.is_empty());
    assert!(host.server.is_none(), "publish-time media chain needs no server program");
}

#[test]
fn upstream_chosen_result_changes_downstream_recipe() {
    let source = "\
use picture, Picture from \"nuxie/media\"

shape Ref
  source: string

source chain(): Picture  needs server
  let base = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"mountain lake\")
  let styled = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"in watercolor\", references=Ref(source=base.address))
  styled

routes nav
  home \"/\"

event client opened()

component App
  resource lake = chain()

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(hero=lake.address)

component Page
  props
    hero: string

  view
    column
      image hero id=\"hero\" width=320 height=180
";
    let files = [("main.pr", source)];
    let first = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(first.media_steps.len(), 2);
    let base = &first.media_steps[0];
    let styled_before = &first.media_steps[1];
    assert_eq!(base.key, "lake/base");
    assert_eq!(styled_before.key, "lake/styled");
    assert_eq!(styled_before.references.len(), 1);
    assert_eq!(styled_before.references[0].field, "source");
    assert_eq!(styled_before.references[0].from_step, "lake/base");
    assert_eq!(styled_before.references[0].from_revision, base.revision);

    let chosen_a = format!("sha256:{}", "1".repeat(64));
    let chosen_b = format!("sha256:{}", "2".repeat(64));
    let resolved_a = [ResolvedMedia {
        recipe: &base.recipe,
        chosen: &chosen_a,
        path: ".nuxie/media/1111.png",
        width: 512,
        height: 512,
        bytes: 1024,
        duration_ms: 0,
        poster: None,
    }];
    let resolved_b = [ResolvedMedia {
        recipe: &base.recipe,
        chosen: &chosen_b,
        path: ".nuxie/media/2222.png",
        width: 512,
        height: 512,
        bytes: 1024,
        duration_ms: 0,
        poster: None,
    }];
    let after_a = check_in_with_media(&files, &[], &[], &resolved_a, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let after_b = check_in_with_media(&files, &[], &[], &resolved_b, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));

    assert_eq!(after_a.media_steps[0].recipe, after_b.media_steps[0].recipe);
    assert_ne!(after_a.media_steps[0].revision, after_b.media_steps[0].revision);
    assert_ne!(
        after_a.media_steps[1].recipe, after_b.media_steps[1].recipe,
        "changing an upstream chosen result must change the downstream recipe"
    );
}

#[test]
fn runtime_input_beneath_source_server_is_refused_with_send_fix() {
    let source = "\
use picture, Picture from \"nuxie/media\"

source hero(topic: string): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=topic)
  still

component App
  state wish = \"a quiet lake\"
  resource lake = hero(topic=wish)
";
    let files = [("main.pr", source)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("runtime input refused");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.runtime_input");
    assert!(refused.refusals[0].message.contains("send make_picture(wish: string): Picture  needs server"), "{}", refused.refusals[0].message);
    assert!(refused.refusals[0].message.contains("mutation"), "{}", refused.refusals[0].message);
}

/// Level 2 (UNIV-8020): finite-domain `enum<...>` and `boolean` inputs to a
/// publish-time picture expand every case at compile time, emit one step per
/// distinct case, and resolve to the live value at run time with no server
/// read or server program.
#[test]
fn enum_and_boolean_inputs_expand_every_case_at_publish() {
    // 1. An enum in a template expands every member.
    let enum_source = "\
use picture from \"nuxie/media\"

routes nav
  home \"/\"

event client opened()

component App
  state plan: enum<\"monthly\", \"annual\"> = \"monthly\"
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${plan} plan hero`)

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action choose_annual
    plan = \"annual\"

  view
    for e in stack(nav) key=e.id
      Page(hero=hero.address, pick=choose_annual)

component Page
  props
    hero: string
    pick: action

  view
    column
      image hero id=\"hero\" width=320 height=180 fit=\"cover\"
      button id=\"annual\" press=pick
        text \"Annual\"
";
    let enum_test = "\
test \"hero address updates with enum state\"
  event opened
  expect route home
  expect has \"hero\"
  expect state hero.address == \"media/hero/monthly\"
  expect state not pending(hero)
  expect state current(hero)
  tap \"annual\"
  expect state hero.address == \"media/hero/annual\"
";
    let files = [("main.pr", enum_source), ("main.test.pr", enum_test)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "hero/monthly");
    assert_eq!(checked.media_steps[0].prompt.as_deref(), Some("monthly plan hero"));
    assert_eq!(checked.media_steps[1].key, "hero/annual");
    assert_eq!(checked.media_steps[1].prompt.as_deref(), Some("annual plan hero"));
    assert_eq!(checked.media_summary.len(), 1);
    assert_eq!(checked.media_summary[0].owner, "hero");
    assert_eq!(checked.media_summary[0].when, MediaWhen::Asset);
    assert_eq!(checked.media_summary[0].pictures, 2);
    let summary = format_media_summary(&checked.media_summary);
    assert!(summary.contains("2 pictures"), "{summary}");

    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(host.plan.tables().reads.is_empty(), "expanded asset emits no ReadRow");
    assert!(host.plan.tables().externs.is_empty(), "expanded asset emits no ExternRow");
    assert!(host.server.is_none(), "expanded asset needs no server program");
    let picture_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|asset| match asset {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(picture_paths, vec!["media/hero/monthly", "media/hero/annual"]);

    // 2. A boolean expands true and false.
    let bool_source = "\
use picture from \"nuxie/media\"

routes nav
  home \"/\"

event client opened()

component App
  state fancy = false
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=fancy ? \"A gold star.\" : \"A plain star.\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action toggle
    fancy = not fancy

  view
    for e in stack(nav) key=e.id
      Page(hero=hero.address, toggle=toggle)

component Page
  props
    hero: string
    toggle: action

  view
    column
      image hero id=\"hero\" width=200 height=200
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let bool_files = [("main.pr", bool_source)];
    let checked = check_in_with_media(&bool_files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&bool_files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "hero/true");
    assert_eq!(checked.media_steps[0].prompt.as_deref(), Some("A gold star."));
    assert_eq!(checked.media_steps[1].key, "hero/false");
    assert_eq!(checked.media_steps[1].prompt.as_deref(), Some("A plain star."));
    let host = emit_for_host(&checked, &bool_files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&bool_files)));
    assert!(host.plan.tables().reads.is_empty());
    assert!(host.server.is_none());
    let bool_picture_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|asset| match asset {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(bool_picture_paths, vec!["media/hero/true", "media/hero/false"]);
}

#[test]
fn source_server_chain_expands_enum_and_cartesian_product_and_supports_selective_regeneration() {
    let source = "\
use picture, Picture from \"nuxie/media\"

shape One
  image_url: string

fn scene(goal: enum<\"calm\", \"sleep\", \"focus\">): string =
  goal == \"calm\" ? \"a still lake at dawn\" : (goal == \"sleep\" ? \"a quiet bedroom at night\" : \"a tidy desk by a window\")

source poster_for(goal: enum<\"calm\", \"sleep\", \"focus\">): Picture  needs server
  let base = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${scene(goal)}, soft painted light.`)
  let clean = picture(model=\"pixelcut/background-removal\", references=One(image_url=base.address))
  clean

routes nav
  home \"/\"

event client opened()

component App
  state goal: enum<\"calm\", \"sleep\", \"focus\"> = \"calm\"
  resource poster = poster_for(goal=goal)

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(hero=poster.address)

component Page
  props
    hero: string

  view
    column
      image hero id=\"hero\" width=320 height=180 fit=\"cover\"
";
    let files = [("main.pr", source)];
    let first = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(first.media_steps.len(), 6, "3 enum cases x 2 chained steps = 6 steps");
    assert_eq!(first.media_summary.len(), 1);
    assert_eq!(first.media_summary[0].pictures, 6);
    assert_eq!(first.media_steps[0].key, "poster/calm/base");
    assert_eq!(first.media_steps[1].key, "poster/calm/clean");
    assert_eq!(first.media_steps[1].references[0].from_step, "poster/calm/base");
    assert_eq!(first.media_steps[2].key, "poster/sleep/base");
    assert_eq!(first.media_steps[3].key, "poster/sleep/clean");
    assert_eq!(first.media_steps[3].references[0].from_step, "poster/sleep/base");
    assert_eq!(first.media_steps[4].key, "poster/focus/base");
    assert_eq!(first.media_steps[5].key, "poster/focus/clean");
    assert_eq!(first.media_steps[5].references[0].from_step, "poster/focus/base");

    // Changing only the `calm` prompt invalidates only `poster/calm/base` (and downstream `clean` once chosen),
    // leaving `sleep` and `focus` recipes completely unchanged.
    let edited = source.replace("a still lake at dawn", "a golden mountain lake");
    let edited_files = [("main.pr", edited.as_str())];
    let second = check_in_with_media(&edited_files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&edited_files)));
    assert_ne!(first.media_steps[0].recipe, second.media_steps[0].recipe);
    assert_eq!(first.media_steps[2].recipe, second.media_steps[2].recipe);
    assert_eq!(first.media_steps[3].recipe, second.media_steps[3].recipe);
    assert_eq!(first.media_steps[4].recipe, second.media_steps[4].recipe);
    assert_eq!(first.media_steps[5].recipe, second.media_steps[5].recipe);

    // Two finite inputs (enum x boolean) expand every pair.
    let pair_source = "\
use picture, Picture from \"nuxie/media\"

source card(goal: enum<\"calm\", \"sleep\">, dark: boolean): Picture  needs server
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${goal} scene, ${dark ? \"night\" : \"day\"}`)
  made

component App
  state goal: enum<\"calm\", \"sleep\"> = \"calm\"
  state dark = false
  resource hero = card(goal=goal, dark=dark)
";
    let pair_files = [("main.pr", pair_source)];
    let pair_checked = check_in_with_media(&pair_files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&pair_files)));
    assert_eq!(pair_checked.media_steps.len(), 4);
    assert_eq!(pair_checked.media_steps[0].key, "hero/calm/true/made");
    assert_eq!(pair_checked.media_steps[1].key, "hero/calm/false/made");
    assert_eq!(pair_checked.media_steps[2].key, "hero/sleep/true/made");
    assert_eq!(pair_checked.media_steps[3].key, "hero/sleep/false/made");
    assert_eq!(pair_checked.media_summary[0].pictures, 4);
}

#[test]
fn identical_recipes_across_expanded_cases_deduplicate_to_one_step() {
    let source = "\
use picture from \"nuxie/media\"

component App
  state plan: enum<\"free\", \"pro\", \"team\"> = \"free\"
  resource badge = picture(model=\"xai/grok-imagine-image-2.0\", prompt=plan == \"free\" ? \"a bronze star\" : \"a gold star\")
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2, "pro and team share one recipe and produce one step");
    assert_eq!(checked.media_summary[0].pictures, 2);
}

#[test]
fn send_server_calling_source_chain_with_enum_expands_at_publish() {
    let source = "\
use picture, Picture from \"nuxie/media\"

source poster_for(goal: enum<\"calm\", \"sleep\">): Picture  needs server
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${goal} poster`)
  made

send fetch_poster(goal: enum<\"calm\", \"sleep\">): Picture  needs server
  let made = poster_for(goal=goal)
  made

event client opened()

component App
  state goal: enum<\"calm\", \"sleep\"> = \"calm\"
  mutation got: Picture

  on opened
    ask

  action ask
    send got = fetch_poster(goal=goal)
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "fetch_poster/made/calm/made");
    assert_eq!(checked.media_steps[1].key, "fetch_poster/made/sleep/made");
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = host.server.expect("send server emits server program");
    assert!(
        !server.tables().externs.iter().any(|row| server.tables().string(row.name) == Some("picture")),
        "expanded publish-time chain in send server omits picture extern:\n{}",
        server.dump()
    );
}

#[test]
fn combinatorial_explosion_of_finite_inputs_hits_work_budget() {
    let mut source = String::from("use picture from \"nuxie/media\"\n\ncomponent App\n");
    for i in 0..24 {
        source.push_str(&format!("  state b{i} = false\n"));
    }
    source.push_str("  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`");
    for i in 0..24 {
        source.push_str(&format!("${{b{i}}}"));
    }
    source.push_str("`)\n");
    let files = [("main.pr", source.as_str())];
    let (result, _) = check_with_work_in_media(&files, &[], &[], &[], "main");
    let refused = result.expect_err("2^24 combinations must hit work budget");
    assert!(
        refused.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work, got: {:?}",
        refused.refusals
    );
}

#[test]
fn fixed_resource_refusals_still_apply_to_expanded_level2_media_resources() {
    let with_refresh = "\
use picture from \"nuxie/media\"

event client opened()

component App
  state plan: enum<\"monthly\", \"annual\"> = \"monthly\"
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${plan} plan hero`)

  on opened
    redo

  action redo
    refresh hero
";
    let files = [("main.pr", with_refresh)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("refresh refused");
    assert_eq!(refused.refusals[0].id, "media.asset_fixed");
}

#[test]
fn image_of_picture_value_teaches_address_field() {
    let source = "\
use picture, Picture from \"nuxie/media\"

routes nav
  home \"/\"

event client opened()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Page(still=lake)

component Page
  props
    still: Picture

  view
    column
      image still id=\"hero\" width=320 height=180
";
    let files = [("main.pr", source)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("Picture value refused");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "image.source");
    assert!(
        refused.refusals[0].message.contains("image still.address"),
        "{}",
        refused.refusals[0].message
    );
    assert!(refused.refusals[0].fix.contains(".address"), "{}", refused.refusals[0].fix);
}

#[test]
fn source_server_steps_only_allow_media_chains() {
    // 1. A media chain beneath `source server` (with plain `let`s + `picture(...)`) compiles.
    let valid = "\
use picture, Picture from \"nuxie/media\"

fn style_note(mood: string): string = `${mood}, natural light`

source hero(topic: string): Picture  needs server
  let note = style_note(mood=\"calm\")
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${topic}, ${note}`)
  still

component App
  resource lake = hero(topic=\"a quiet lake\")
";
    let valid_files = [("main.pr", valid)];
    let checked = check_in_with_media(&valid_files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&valid_files)));
    assert_eq!(checked.media_steps.len(), 1);
    assert_eq!(checked.media_steps[0].prompt.as_deref(), Some("a quiet lake, calm, natural light"));

    // 2. `track(...)` beneath `source server` is refused with `steps.place`.
    let with_track = "\
use picture, Picture from \"nuxie/media\"
use track from \"nuxie/person\"

source hero(topic: string): Picture  needs server
  track(\"hero_built\")
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=topic)
  still

component App
  resource lake = hero(topic=\"a quiet lake\")
";
    let track_files = [("main.pr", with_track)];
    let refused = check_in_with_media(&track_files, &[], &[], &[], "main").expect_err("track beneath source server refused");
    assert_eq!(refused.refusals[0].id, "steps.place", "{refused:#?}");
    assert!(refused.refusals[0].message.contains("needs server"), "{}", refused.refusals[0].message);

    // 3. A `source server` body with no maker at all is refused with `steps.place`.
    let no_maker = "\
source greeting(topic: string): string  needs server
  let full = `hello ${topic}`
  full

component App
  resource msg = greeting(topic=\"world\")
";
    let no_maker_files = [("main.pr", no_maker)];
    let refused = check_in_with_media(&no_maker_files, &[], &[], &[], "main").expect_err("non-media source server body refused");
    assert_eq!(refused.refusals[0].id, "steps.place", "{refused:#?}");
    assert!(refused.refusals[0].message.contains("nuxie/media"), "{}", refused.refusals[0].message);

    // 4. Reading a non-media source (`customer()`) beneath `source server` is refused with `steps.place`.
    let with_customer = "\
use picture, Picture from \"nuxie/media\"
use customer from \"nuxie/person\"

shape Who
  city: string

source hero(): Picture  needs server
  let who: Who = customer()
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=who.city)
  still

component App
  resource lake = hero()
";
    let customer_files = [("main.pr", with_customer)];
    let refused = check_in_with_media(&customer_files, &[], &[], &[], "main").expect_err("customer() beneath source server refused");
    assert_eq!(refused.refusals[0].id, "steps.place", "{refused:#?}");
    assert!(refused.refusals[0].message.contains("needs server"), "{}", refused.refusals[0].message);
}

#[test]
fn unsupported_level1_input_is_refused_and_runtime_type_matches() {
    // 1. A valid Nux expression level-1 evaluation does not work out (a duration)
    //    is refused with `media.runtime_input`, never silently left as a runtime server read.
    let duration_setting = "\
use picture from \"nuxie/media\"

shape Opts
  wait: duration

component App
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\", settings=Opts(wait=2s))
";
    let files = [("main.pr", duration_setting)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("unsupported duration refused");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.runtime_input");
    assert!(refused.refusals[0].message.contains("2s"), "{}", refused.refusals[0].message);

    // 2. Non-text runtime input proposes the right parameter type (`number`, not `string`).
    let numeric_state = "\
use picture from \"nuxie/media\"

shape Opts
  seed: number

component App
  state seed = 7
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\", settings=Opts(seed=seed))
";
    let files = [("main.pr", numeric_state)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("numeric state refused");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.runtime_input");
    assert!(
        refused.refusals[0].message.contains("make_picture(seed: number): Picture"),
        "{}",
        refused.refusals[0].message
    );
}

#[test]
fn picture_refusal_messages_avoid_shape_collision_and_teach_exact_fixes() {
    // 1. Loose setting proposes `shape Tall` (never `shape Picture`).
    let loose = "\
use picture from \"nuxie/media\"

component App
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\", aspect_ratio=\"9:16\")
";
    let files = [("main.pr", loose)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("loose setting refused");
    assert_eq!(refused.refusals[0].id, "call.arguments");
    assert!(refused.refusals[0].message.contains("shape Tall"), "{}", refused.refusals[0].message);
    assert!(
        refused.refusals[0].message.contains("settings=Tall(aspect_ratio=\"9:16\")"),
        "{}",
        refused.refusals[0].message
    );
    assert!(!refused.refusals[0].message.contains("shape Picture"), "{}", refused.refusals[0].message);

    // 2. If `Tall` is already declared, another free name is chosen (still never `Picture`).
    let tall_taken = "\
use picture from \"nuxie/media\"

shape Tall
  h: number

component App
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\", aspect_ratio=\"9:16\")
";
    let files = [("main.pr", tall_taken)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("loose setting refused");
    assert_eq!(refused.refusals[0].id, "call.arguments");
    assert!(!refused.refusals[0].message.contains("`shape Tall`"), "{}", refused.refusals[0].message);
    assert!(!refused.refusals[0].message.contains("`shape Picture`"), "{}", refused.refusals[0].message);

    // 3. Plain reference proposes `shape Start` with `first_frame_url: string` (never `shape Picture`, never `address: string`).
    let plain_ref = "\
use picture from \"nuxie/media\"

component App
  resource base = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")
  resource remix = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"at dusk\", references=base.address)
";
    let files = [("main.pr", plain_ref)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main").expect_err("plain reference refused");
    assert_eq!(refused.refusals[0].id, "call.shape_needed");
    assert!(refused.refusals[0].message.contains("shape Start"), "{}", refused.refusals[0].message);
    assert!(refused.refusals[0].message.contains("first_frame_url: string"), "{}", refused.refusals[0].message);
    assert!(
        refused.refusals[0].message.contains("references=Start(first_frame_url=base.address)"),
        "{}",
        refused.refusals[0].message
    );
    assert!(!refused.refusals[0].message.contains("shape Picture"), "{}", refused.refusals[0].message);
    assert!(!refused.refusals[0].message.contains("address: string"), "{}", refused.refusals[0].message);
}

#[test]
fn picture_in_send_server_emits_library_extern_in_server_program() {
    let source = "\
use picture, Picture from \"nuxie/media\"

send make_sticker(wish: string): Picture  needs server
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish)
  made

event client opened()

component App
  state wish = \"a fox\"
  mutation made: Picture

  on opened
    draw

  action draw
    send made = make_sticker(wish=wish)
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = host.server.expect("send server emits a server program");
    let tables = server.tables();
    let has_picture = tables.externs.iter().any(|row| {
        tables.string(row.name) == Some("picture")
            && matches!(row.by, primer_plan::AnsweredBy::Library(lib) if tables.string(lib) == Some("nuxie/media"))
    });
    assert!(has_picture, "server program holds nuxie/media picture extern:\n{}", server.dump());
    assert!(checked.media_steps.is_empty(), "runtime picture is not a publish-time asset");
    assert_eq!(
        format_media_summary(&checked.media_summary),
        "media\n  make_sticker  made  request  1 picture each send\n"
    );
    let phone_tables = host.plan.tables();
    assert!(
        !phone_tables.externs.iter().any(|row| phone_tables.string(row.name) == Some("picture")),
        "phone plan must not hold the server step's picture extern:\n{}",
        host.plan.dump()
    );
}

#[test]
fn send_server_mixes_publish_asset_and_runtime_request_steps() {
    let source = "\
use picture, Picture from \"nuxie/media\"
use customer, track from \"nuxie/person\"

shape Customer
  favorite_place: option<string>

shape Styled
  image_urls: string[]

shape Made
  address: string

send make_keepsake()  needs server
  let who: Customer = customer()
  let style = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"Flat paper cutout, warm palette, no lettering.\")
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${match who.favorite_place { case some(place) => place, case none => \"a quiet beach\" }} at dusk, in the style of the reference.`, references=Styled(image_urls=[style.address]))
  track(\"keepsake_made\", props=Made(address=made.address))

event client opened()

component App
  on opened
    ask

  action ask
    make_keepsake()
";
    let files = [("main.pr", source)];
    let first = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));

    // Only `style` is discovered as a publish-time asset; `made` stays a runtime call.
    assert_eq!(first.media_steps.len(), 1);
    let style_step = &first.media_steps[0];
    assert_eq!(style_step.key, "make_keepsake/style");
    assert_eq!(style_step.resource, "make_keepsake");
    assert_eq!(style_step.step.as_deref(), Some("style"));
    assert_eq!(style_step.address, "media/make_keepsake/style");
    assert_eq!(
        format_media_summary(&first.media_summary),
        "media\n  make_keepsake  style  asset    1 picture\n  make_keepsake  made   request  1 picture each send\n"
    );

    // Recompile with a chosen result for `style`: the server program holds its
    // resolved address as a constant, with only 2 runtime mutations (`customer` and `made`).
    let resolved_path = "https://cdn.nuxie.ai/media-generation/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/image";
    let chosen = format!("sha256:{}", "a".repeat(64));
    let resolved = [ResolvedMedia {
        recipe: &style_step.recipe,
        chosen: &chosen,
        path: resolved_path,
        width: 1024,
        height: 1024,
        bytes: 4096,
        duration_ms: 0,
        poster: None,
    }];
    let second = check_in_with_media(&files, &[], &[], &resolved, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&second, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = host.server.expect("make_keepsake emits server program");
    let tables = server.tables();
    assert_eq!(
        tables.mutations.len(),
        2,
        "only `who` (customer) and `made` (runtime picture) wait at run time:\n{}",
        server.dump()
    );
    assert!(
        server.dump().contains(resolved_path),
        "server program holds resolved publish-time style address:\n{}",
        server.dump()
    );
}

#[test]
fn send_server_with_only_publish_asset_omits_picture_extern() {
    let source = "\
use picture, Picture from \"nuxie/media\"

send banner(): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"Warm morning hills, no lettering.\")
  still

event client opened()

component App
  mutation got: Picture

  on opened
    ask

  action ask
    send got = banner()
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 1);
    assert_eq!(
        format_media_summary(&checked.media_summary),
        "media\n  banner  still  asset    1 picture\n"
    );
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let server = host.server.expect("banner emits server program");
    let tables = server.tables();
    assert!(
        tables.mutations.is_empty(),
        "no runtime mutation needed when every picture step is known at publish:\n{}",
        server.dump()
    );
    assert!(
        !tables.externs.iter().any(|row| tables.string(row.name) == Some("picture")),
        "server program omits picture extern when all steps are resolved at publish:\n{}",
        server.dump()
    );
}

#[test]
fn send_server_calling_source_chain_with_runtime_input_is_refused() {
    let source = "\
use picture, Picture from \"nuxie/media\"

source hero(topic: string): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=topic)
  still

send sticker(wish: string): Picture  needs server
  let made = hero(topic=wish)
  made

event client opened()

component App
  state wish = \"\"
  mutation made: Picture

  on opened
    draw

  action draw
    send made = sticker(wish=wish)
";
    let files = [("main.pr", source)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main")
        .expect_err("source server media chain with runtime input must be refused");
    assert_eq!(refused.refusals[0].id, "media.runtime_input");
}

#[test]
fn send_server_chained_runtime_pictures_are_both_requests() {
    let source = "\
use picture, Picture from \"nuxie/media\"

shape One
  image_url: string

send cutout_sticker(wish: string): Picture  needs server
  let raw = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish)
  let clean = picture(model=\"pixelcut/background-removal\", references=One(image_url=raw.address))
  clean

event client opened()

component App
  state wish = \"a fox\"
  mutation made: Picture

  on opened
    draw

  action draw
    send made = cutout_sticker(wish=wish)
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(checked.media_steps.is_empty());
    assert_eq!(
        format_media_summary(&checked.media_summary),
        "media\n  cutout_sticker  raw    request  1 picture each send\n  cutout_sticker  clean  request  1 picture each send\n"
    );
}

#[test]
fn doubling_prompt_is_refused_by_work_budget_and_ordinary_chain_charge_is_small() {
    // 40 doublings (2^40 bytes if unbudgeted) must hit `limit.work` quickly.
    let mut doubled = String::new();
    doubled.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    doubled.push_str("fn double(s: string): string = `${s}${s}`\n\n");
    doubled.push_str("source blowup(): Picture  needs server\n");
    doubled.push_str("  let s0 = \"a\"\n");
    for i in 1..=40 {
        doubled.push_str(&format!("  let s{i} = double(s=s{})\n", i - 1));
    }
    doubled.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=s40)\n");
    doubled.push_str("  still\n\n");
    doubled.push_str("component App\n");
    doubled.push_str("  resource hero = blowup()\n");
    let files = [("main.pr", doubled.as_str())];
    let (result, _work) = check_with_work_in_media(&files, &[], &[], &[], "main");
    let refused = result.expect_err("doubled prompt must hit work budget");
    assert!(
        refused.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work, got: {:?}",
        refused.refusals
    );

    // An ordinary chain charges only a small fraction of the budget.
    let chain = "\
use picture, Picture from \"nuxie/media\"

shape One
  image_url: string

source hero(topic: string): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`${topic}, crisp morning mist`)
  let clean = picture(model=\"pixelcut/background-removal\", references=One(image_url=still.address))
  clean

component App
  resource lake = hero(topic=\"a quiet lake at dawn\")
";
    let chain_files = [("main.pr", chain)];
    let (chain_ok, chain_work) = check_with_work_in_media(&chain_files, &[], &[], &[], "main");
    assert!(chain_ok.is_ok(), "ordinary chain compiles");
    assert!(
        chain_work.spent < chain_work.budget / 10,
        "ordinary chain charge should be small: spent={} budget={}",
        chain_work.spent,
        chain_work.budget
    );
}

#[test]
fn refresh_on_publish_time_media_resource_is_refused_in_checker() {
    let source = "\
use picture, Picture from \"nuxie/media\"

event client opened()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")

  on opened
    redo

  action redo
    refresh lake
";
    let files = [("main.pr", source)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main")
        .expect_err("refresh on publish-time media resource must be refused in checker");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.asset_fixed");
    assert!(
        refused.refusals[0].message.contains("fixed") || refused.refusals[0].message.contains("publish"),
        "{}",
        refused.refusals[0].message
    );
}

#[test]
fn given_on_publish_time_media_resource_in_test_is_refused_in_checker() {
    let main = "\
use picture, Picture from \"nuxie/media\"

event client opened()

component App
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")

  on opened
    noop

  action noop
";
    let test = "\
test \"tries to stub a publish-time picture\"
  given lake.address = \"https://example.com/a.png\"
  event opened
  expect state lake.address == \"https://example.com/a.png\"
";
    let files = [("main.pr", main), ("main.test.pr", test)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main")
        .expect_err("given on publish-time media resource must be refused in checker");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.asset_fixed");
    assert!(
        refused.refusals[0].message.contains("media/lake"),
        "expected stand-in form in message: {}",
        refused.refusals[0].message
    );
}

#[test]
fn when_on_publish_time_media_resource_is_refused_in_checker() {
    let source = "\
use picture, Picture from \"nuxie/media\"

component App
  state enabled = true
  resource lake = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")  when enabled
";
    let files = [("main.pr", source)];
    let refused = check_in_with_media(&files, &[], &[], &[], "main")
        .expect_err("when on publish-time media resource must be refused in checker");
    assert_eq!(refused.refusals.len(), 1, "{refused:#?}");
    assert_eq!(refused.refusals[0].id, "media.asset_fixed");
    assert!(
        refused.refusals[0].message.contains("if"),
        "expected view if guidance: {}",
        refused.refusals[0].message
    );
}

#[test]
fn media_resources_evaluate_in_dependency_order() {
    let source = "\
use picture, Picture from \"nuxie/media\"

shape One
  image_url: string

component App
  resource clean = picture(model=\"pixelcut/background-removal\", references=One(image_url=still.address))
  resource still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"a quiet lake\")
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "still");
    assert_eq!(checked.media_steps[1].key, "clean");
    assert_eq!(checked.media_steps[1].references.len(), 1);
    assert_eq!(checked.media_steps[1].references[0].from_step, "still");
}

#[test]
fn every_copying_form_in_media_evaluation_is_charged_to_work_budget() {
    fn expect_work_limit(label: &str, source: &str) {
        let files = [("main.pr", source)];
        let (result, _work) = check_with_work_in_media(&files, &[], &[], &[], "main");
        let refused = result.expect_err(&format!("{label}: expected limit.work refusal"));
        assert!(
            refused.refusals.iter().any(|r| r.id == "limit.work"),
            "{label}: expected limit.work, got: {:?}",
            refused.refusals
        );
        assert!(
            refused.refusals.iter().all(|r| r.id == "limit.work"),
            "{label}: unexpected non-budget refusal: {:?}",
            refused.refusals
        );
    }

    // 1. `let` binding read twice (40 doublings).
    let mut let_double = String::new();
    let_double.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    let_double.push_str("source blowup(): Picture  needs server\n");
    let_double.push_str("  let s0 = \"a\"\n");
    for i in 1..=40 {
        let_double.push_str(&format!("  let s{i} = `${{s{}}}${{s{}}}`\n", i - 1, i - 1));
    }
    let_double.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=s40)\n");
    let_double.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("let read twice", &let_double);

    // 2a. `match` arm binding doubling text 40 times.
    let mut match_text = String::new();
    match_text.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    match_text.push_str("source blowup(): Picture  needs server\n");
    match_text.push_str("  let m0 = \"a\"\n");
    for i in 1..=40 {
        match_text.push_str(&format!(
            "  let m{i} = match some(m{}) {{ case some(v) => `${{v}}${{v}}`, case none => \"\" }}\n",
            i - 1
        ));
    }
    match_text.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=m40)\n");
    match_text.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("match arm binding text 40x", &match_text);

    // 2b. Pure nested `match` arm binding (zero intermediate `let`, zero templates:
    //     directly exercises `Read::Matched` and `Env` cloning via `clone_media_value`).
    //     24 levels stay below the 32-level type nesting cap while producing 2^24
    //     record nodes (far above the 1 MiB WORK_FLOOR).
    let mut pure_match = String::new();
    pure_match.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    pure_match.push_str("shape N0\n  x: string\n");
    for i in 1..=24 {
        pure_match.push_str(&format!("shape N{i}\n  a: N{}\n  b: N{}\n", i - 1, i - 1));
    }
    pure_match.push_str("shape Wrap\n  tree: option<N24>\n");
    pure_match.push_str("\nsource blowup(): Picture  needs server\n");
    pure_match.push_str("  let tree: option<N24> = ");
    for i in 0..24 {
        if i == 0 {
            pure_match.push_str("match some(N0(x=\"aaaaaaaaaaaaaaaa\")) { case some(v0) => ");
        } else {
            pure_match.push_str(&format!(
                "match some(N{i}(a=v{}, b=v{})) {{ case some(v{i}) => ",
                i - 1,
                i - 1
            ));
        }
    }
    pure_match.push_str("some(N24(a=v23, b=v23))");
    for _ in 0..24 {
        pure_match.push_str(", case none => none }");
    }
    pure_match.push_str("\n  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"ok\", settings=Wrap(tree=tree))\n");
    pure_match.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("nested match arm binding", &pure_match);

    // 3. Shape field doubling (40 doublings through a single-depth shape field read).
    let mut shape_field = String::new();
    shape_field.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    shape_field.push_str("shape Box\n  text: string\n\n");
    shape_field.push_str("source blowup(): Picture  needs server\n");
    shape_field.push_str("  let b0 = Box(text=\"a\")\n");
    for i in 1..=40 {
        shape_field.push_str(&format!(
            "  let b{i} = Box(text=`${{b{}.text}}${{b{}.text}}`)\n",
            i - 1,
            i - 1
        ));
    }
    shape_field.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=b40.text)\n");
    shape_field.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("shape field doubling 40x", &shape_field);

    // 4. List doubling (14 nested list levels, type depth 28 <= 32, 256-byte leaf => 4 MiB).
    let mut list_double = String::new();
    list_double.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    list_double.push_str("shape L0\n  x: string\n");
    for i in 1..=14 {
        list_double.push_str(&format!("shape L{i}\n  items: L{}[]\n", i - 1));
    }
    list_double.push_str("\nsource blowup(): Picture  needs server\n");
    list_double.push_str(&format!("  let l0 = L0(x=\"{}\")\n", "a".repeat(256)));
    for i in 1..=14 {
        list_double.push_str(&format!("  let l{i} = L{i}(items=[l{}, l{}])\n", i - 1, i - 1));
    }
    list_double.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"ok\", settings=l14)\n");
    list_double.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("list doubling", &list_double);

    // 5. Call argument to a `fn` (40 doublings).
    let mut fn_double = String::new();
    fn_double.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    fn_double.push_str("fn dup(s: string): string = `${s}${s}`\n\n");
    fn_double.push_str("source blowup(): Picture  needs server\n");
    fn_double.push_str("  let f0 = \"a\"\n");
    for i in 1..=40 {
        fn_double.push_str(&format!("  let f{i} = dup(s=f{})\n", i - 1));
    }
    fn_double.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=f40)\n");
    fn_double.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("fn call argument", &fn_double);

    // 6. Call argument to a `source server` chain (4 stages x 10 doublings = 40 doublings).
    let mut chain_double = String::new();
    chain_double.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    chain_double.push_str("source leaf(p0: string): Picture  needs server\n");
    chain_double.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=p0)\n");
    chain_double.push_str("  still\n\n");
    for stage in (0..4).rev() {
        let next = if stage == 3 { "leaf".to_owned() } else { format!("stage{}", stage + 1) };
        chain_double.push_str(&format!("source stage{stage}(p0: string): Picture  needs server\n"));
        for i in 1..=10 {
            chain_double.push_str(&format!("  let p{i} = `${{p{}}}${{p{}}}`\n", i - 1, i - 1));
        }
        chain_double.push_str(&format!("  let out = {next}(p0=p10)\n"));
        chain_double.push_str("  out\n\n");
    }
    chain_double.push_str("component App\n  resource hero = stage0(p0=\"a\")\n");
    expect_work_limit("source server chain argument", &chain_double);

    // 7. Template doubling (40 doublings).
    let mut tmpl_double = String::new();
    tmpl_double.push_str("use picture, Picture from \"nuxie/media\"\n\n");
    tmpl_double.push_str("source blowup(): Picture  needs server\n");
    tmpl_double.push_str("  let t0 = \"a\"\n");
    for i in 1..=40 {
        tmpl_double.push_str(&format!("  let t{i} = `${{t{}}}${{t{}}}`\n", i - 1, i - 1));
    }
    tmpl_double.push_str("  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=t40)\n");
    tmpl_double.push_str("  still\n\ncomponent App\n  resource hero = blowup()\n");
    expect_work_limit("template doubling", &tmpl_double);

    // 8. On-request `send server` evaluation path (nested `match` + `if` env copy).
    let mut send_double = String::new();
    send_double.push_str("use picture, Picture from \"nuxie/media\"\n");
    send_double.push_str("use track from \"nuxie/person\"\n\n");
    send_double.push_str("shape R0\n  x: string\n");
    for i in 1..=24 {
        send_double.push_str(&format!("shape R{i}\n  a: R{}\n  b: R{}\n", i - 1, i - 1));
    }
    send_double.push_str("shape SendWrap\n  tree: option<R24>\n");
    send_double.push_str("shape Out\n  address: string\n");
    send_double.push_str("\nsend blowup(wish: string)  needs server\n");
    send_double.push_str("  let tree: option<R24> = ");
    for i in 0..24 {
        if i == 0 {
            send_double.push_str("match some(R0(x=\"aaaaaaaaaaaaaaaa\")) { case some(v0) => ");
        } else {
            send_double.push_str(&format!(
                "match some(R{i}(a=v{}, b=v{})) {{ case some(v{i}) => ",
                i - 1,
                i - 1
            ));
        }
    }
    send_double.push_str("some(R24(a=v23, b=v23))");
    for _ in 0..24 {
        send_double.push_str(", case none => none }");
    }
    send_double.push_str("\n  if wish == \"fast\"\n");
    send_double.push_str("    let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish, settings=SendWrap(tree=tree))\n");
    send_double.push_str("    track(\"done\", props=Out(address=made.address))\n");
    send_double.push_str("  else\n");
    send_double.push_str("    let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=wish, settings=SendWrap(tree=tree))\n");
    send_double.push_str("    track(\"done\", props=Out(address=made.address))\n\n");
    send_double.push_str("event client opened()\n\ncomponent App\n  state wish = \"fox\"\n  on opened\n    draw\n  action draw\n    blowup(wish=wish)\n");
    expect_work_limit("on-request send server path", &send_double);
}

#[test]
fn send_server_if_branches_with_same_let_name_get_distinct_media_keys() {
    let source = "\
use picture, Picture from \"nuxie/media\"
use track from \"nuxie/person\"

shape Out
  address: string

send sticker(fancy: boolean)  needs server
  if fancy
    let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"A gold star.\")
    track(\"sticker\", props=Out(address=made.address))
  else
    let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"A plain star.\")
    track(\"sticker\", props=Out(address=made.address))

event client opened()

component App
  state fancy = true

  on opened
    ask

  action ask
    sticker(fancy=fancy)
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "sticker/made");
    assert_eq!(checked.media_steps[0].prompt.as_deref(), Some("A gold star."));
    assert_eq!(checked.media_steps[1].key, "sticker/made/2");
    assert_eq!(checked.media_steps[1].prompt.as_deref(), Some("A plain star."));

    // Same rule when two branches call a media-using `source server` under the same `let` name.
    let via_source = "\
use picture, Picture from \"nuxie/media\"
use track from \"nuxie/person\"

shape Out
  address: string

source star(desc: string): Picture  needs server
  let still = picture(model=\"xai/grok-imagine-image-2.0\", prompt=desc)
  still

send badge(fancy: boolean)  needs server
  if fancy
    let made = star(desc=\"A gold star.\")
    track(\"badge\", props=Out(address=made.address))
  else
    let made = star(desc=\"A plain star.\")
    track(\"badge\", props=Out(address=made.address))

event client opened()

component App
  state fancy = true

  on opened
    ask

  action ask
    badge(fancy=fancy)
";
    let files = [("main.pr", via_source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "badge/made/still");
    assert_eq!(checked.media_steps[1].key, "badge/made/2/still");
}

#[test]
fn send_server_match_arms_with_same_let_name_get_distinct_media_keys() {
    let source = "\
use picture, Picture from \"nuxie/media\"
use track from \"nuxie/person\"

shape Out
  address: string

send medal(note: option<string>)  needs server
  match note
    case some(label)
      let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"A gold medal.\")
      track(\"medal\", props=Out(address=made.address))
    case none
      let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"A plain medal.\")
      track(\"medal\", props=Out(address=made.address))

event client opened()

component App
  state note: option<string> = none

  on opened
    ask

  action ask
    medal(note=note)
";
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 2);
    assert_eq!(checked.media_steps[0].key, "medal/made");
    assert_eq!(checked.media_steps[0].prompt.as_deref(), Some("A gold medal."));
    assert_eq!(checked.media_steps[1].key, "medal/made/2");
    assert_eq!(checked.media_steps[1].prompt.as_deref(), Some("A plain medal."));
}

#[test]
fn source_server_20_booleans_with_large_dead_literal_hits_work_limit_without_cloning_ast() {
    let mut params = String::new();
    let mut args = String::new();
    let mut states = String::new();
    let mut prompt_parts = String::new();
    for i in 0..20 {
        if i > 0 {
            params.push_str(", ");
            args.push_str(", ");
            prompt_parts.push('-');
        }
        params.push_str(&format!("b{i}: boolean"));
        args.push_str(&format!("b{i}=b{i}"));
        states.push_str(&format!("  state b{i} = false\n"));
        prompt_parts.push_str(&format!("${{b{i} ? \"1\" : \"0\"}}"));
    }
    // Put a 256 KiB dead-branch literal inside the `source server` body.
    // Previously `eval_media_source_call` cloned `CheckedSteps` (including this
    // literal) on every combination in the odometer loop, blowing up memory
    // before `limit.work` fired. With `Rc<StepsDecl>` and precomputed
    // `let_names`, `limit.work` fires quickly with no AST clones.
    let big_literal = "x".repeat(256 * 1024);
    let source = format!(
        "\
use picture, Picture from \"nuxie/media\"

source poster({params}): Picture  needs server
  let unused = false ? \"{big_literal}\" : \"\"
  let made = picture(model=\"xai/grok-imagine-image-2.0\", prompt=`{prompt_parts}${{unused}}`)
  made

component App
{states}  resource hero = poster({args})
"
    );
    let files = [("main.pr", source.as_str())];
    let refused = check_in_with_media(&files, &[], &[], &[], "main")
        .expect_err("20-boolean source chain must refuse with limit.work");
    assert!(
        refused.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work refusal, got: {}",
        refused.text(&files)
    );
}

#[test]
fn runtime_image_string_compiles_with_image_asset_binding_and_no_static_picture_asset() {
    // DESIGN-media-library.md §4.3 `sticker` + mutation + prop + inline `for`.
    let source = r#"use picture, Picture from "nuxie/media"

routes nav
  home "/"

event client opened()

send make_sticker(wish: string): Picture  needs server
  let made = picture(model="xai/grok-imagine-image-2.0", prompt=wish)
  made

component App
  state wish: string = "a tiny whale"
  state mine: string = ""
  state urls: string[] = ["https://cdn.nuxie.io/a.png", "https://cdn.nuxie.io/b.png"]
  mutation made: Picture

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action make
    send made = make_sticker(wish=wish)

  action apply_made
    mine = match made { case some(p) => p.address, case none => "" }

  view
    for e in stack(nav) key=e.id
      Home(mine=mine, mut_url=match made { case some(p) => p.address, case none => "" }, urls=urls)

component Preview
  props
    photo: string
  view
    image photo id="prop_pic" width=120 height=120 fit="contain"

component Home
  props
    mine: string
    mut_url: string
    urls: string[]
  view
    column
      image mine id="mine_pic" width=240 height=240 fit="cover"
      image mut_url id="mut_pic" width=180 height=180 fit="fill"
      Preview(photo=mine)
      for url in urls key=url
        image url width=64 height=64
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(checked.media_steps.is_empty(), "send server picture has no publish-time media steps");
    assert!(
        !host.scene.assets.iter().any(|asset| matches!(asset, primer_plan::SceneAsset::Picture { .. })),
        "runtime `image <string>` must not emit static SceneAsset::Picture entries: {:?}",
        host.scene.assets
    );
    let image_targets: Vec<_> = host
        .plan
        .tables()
        .binding_targets
        .iter()
        .filter(|target| target.kind == primer_plan::property::ValueKind::ImageAsset)
        .collect();
    assert_eq!(image_targets.len(), 4, "expected 4 ImageAsset targets (mine, mut_pic, prop_pic, for row): {image_targets:?}");
    for target in &image_targets {
        assert_eq!(target.property, 206, "ImageAsset targets ImageBase::assetIdPropertyKey (206)");
    }
}

#[test]
fn runtime_image_non_string_and_template_still_refuse_with_image_source() {
    let num_src = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state count: number = 1
  view
    column
      image count width=100 height=100
"#;
    let num_files = [("main.pr", num_src)];
    let refused = check_in_with_media(&num_files, &[], &[], &[], "main")
        .expect_err("non-string expression on image must be refused");
    assert_eq!(refused.refusals[0].id, "image.source", "{refused:#?}");

    let tmpl_src = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state mine: string = "https://cdn.nuxie.io/a.png"
  view
    column
      image `${mine}` width=100 height=100
"#;
    let tmpl_files = [("main.pr", tmpl_src)];
    let refused = check_in_with_media(&tmpl_files, &[], &[], &[], "main")
        .expect_err("template on image must still be refused");
    assert_eq!(refused.refusals[0].id, "image.source", "{refused:#?}");
}

#[test]
fn level3_multi_hop_props_shapes_and_child_state_bundle_all_static_media_pictures() {
    let source = r#"use picture, Picture from "nuxie/media"

shape Banner
  still: Picture
  title: string

routes nav
  home "/"

event client opened()

component App
  resource dawn = picture(model="xai/grok-imagine-image-2.0", prompt="a calm lake at dawn")
  resource dusk = picture(model="xai/grok-imagine-image-2.0", prompt="a quiet lake at dusk")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page(banner=Banner(still=dawn, title="Lake"), alt=dusk)

component Page
  props
    banner: Banner
    alt: Picture
  view
    column
      Frame day=banner.still night=alt

component Frame
  props
    day: Picture
    night: Picture
  view
    column
      Card(day_url=day.address, night_url=night.address)

component Card
  props
    day_url: string
    night_url: string
  state dark = false
  derive shown = dark ? night_url : day_url
  action toggle
    dark = not dark
  view
    column
      image shown id="card_pic" width=240 height=160 fit="cover"
      button press=toggle
        text "Toggle"
"#;
    let files = [("main.pr", source)];
    let discovered = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(discovered.media_steps.len(), 2);

    let chosen_a = format!("sha256:{}", "a".repeat(64));
    let chosen_b = format!("sha256:{}", "b".repeat(64));
    let resolved = [
        ResolvedMedia {
            recipe: &discovered.media_steps[0].recipe,
            chosen: &chosen_a,
            path: "media/dawn.png",
            width: 640,
            height: 360,
            bytes: 4096,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &discovered.media_steps[1].recipe,
            chosen: &chosen_b,
            path: "media/dusk.png",
            width: 640,
            height: 360,
            bytes: 4096,
            duration_ms: 0,
            poster: None,
        },
    ];
    let checked = check_in_with_media(&files, &[], &[], &resolved, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(host.server.is_none(), "publish-time media through components emits no server program");
    let pictures: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|asset| match asset {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(pictures.contains(&"media/dawn.png"), "dawn bundled: {pictures:?}");
    assert!(pictures.contains(&"media/dusk.png"), "dusk bundled: {pictures:?}");
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "fully static Level-3 multi-hop props must ship as static PictureChoices, not runtime ImageAsset"
    );
}

#[test]
fn level3_for_over_literal_media_lists_and_optional_match_props_bundle_static_assets() {
    let source = r#"use picture, Picture from "nuxie/media"

routes nav
  home "/"

event client opened()

component App
  resource dawn = picture(model="xai/grok-imagine-image-2.0", prompt="a calm lake at dawn")
  resource dusk = picture(model="xai/grok-imagine-image-2.0", prompt="a quiet lake at dusk")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Gallery(dawn=dawn, dusk=dusk)

component Tile
  props
    pic: Picture
  view
    image pic.address width=100 height=100 fit="cover"

component OptionalCard
  props
    maybe: option<Picture>
  view
    column
      match maybe
        case some(p)
          image p.address width=120 height=120 fit="cover"
        case none
          text "None"

component Gallery
  props
    dawn: Picture
    dusk: Picture
  view
    column
      for url in [dawn.address, dusk.address] key=url
        image url width=80 height=80
      for pic in [dawn, dusk] key=pic.address
        Tile(pic=pic)
      OptionalCard(maybe=some(dawn))
      OptionalCard(maybe=none)
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let pictures: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|asset| match asset {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(pictures.contains(&"media/dawn"), "dawn bundled: {pictures:?}");
    assert!(pictures.contains(&"media/dusk"), "dusk bundled: {pictures:?}");
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "for-over-media-list and optional-match props must resolve statically without runtime ImageAsset"
    );
}

#[test]
fn level3_folder_picture_props_and_mixed_media_folder_branches_bundle_static_assets() {
    let source = r#"use picture from "nuxie/media"

routes nav
  home "/"

event client opened()

component App
  state use_gen = false
  resource dawn = picture(model="xai/grok-imagine-image-2.0", prompt="a calm lake at dawn")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(hero=(use_gen ? dawn.address : "assets/fallback.png"), static_only="assets/fallback.png")

component Home
  props
    hero: string
    static_only: string
  view
    column
      image hero width=200 height=120 fit="cover"
      image static_only width=100 height=100 fit="contain"
"#;
    let files = [("main.pr", source)];
    let folder_assets = [Asset {
        path: "assets/fallback.png",
        kind: AssetKind::Picture { width: 320, height: 240 },
        bytes: 2048,
    }];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let pictures: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|asset| match asset {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(pictures.contains(&"media/dawn"), "generated picture bundled: {pictures:?}");
    assert!(pictures.contains(&"assets/fallback.png"), "folder picture bundled: {pictures:?}");
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "mixed static media + folder picture prop must ship statically without runtime ImageAsset"
    );
}

#[test]
fn level3_mixed_static_and_dynamic_prop_callers_fall_back_to_runtime_image_asset() {
    let source = r#"use picture from "nuxie/media"

routes nav
  home "/"

event client opened()

component App
  state custom_url: string = ""
  resource dawn = picture(model="xai/grok-imagine-image-2.0", prompt="a calm lake at dawn")

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(gen_url=dawn.address, dyn_url=custom_url)

component SharedImage
  props
    url: string
  view
    image url width=160 height=160 fit="cover"

component Home
  props
    gen_url: string
    dyn_url: string
  view
    column
      SharedImage(url=gen_url)
      SharedImage(url=dyn_url)
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 1);
    let runtime_targets = host
        .plan
        .tables()
        .binding_targets
        .iter()
        .filter(|t| t.kind == primer_plan::property::ValueKind::ImageAsset)
        .count();
    assert_eq!(
        runtime_targets, 1,
        "SharedImage with both static and dynamic callers must fall back cleanly to Gap G3 ImageAsset"
    );
    assert!(
        host.scene
            .assets
            .iter()
            .any(|asset| matches!(asset, primer_plan::SceneAsset::Picture { path, .. } if path == "media/dawn")),
        "runtime ImageAsset fallback must keep generated media/dawn bundled in scene.assets: {:?}",
        host.scene.assets
    );
}

/// UNIV-8327 (P1 #1 & P1 #2): syntax enum comparisons (`mode == "a"`),
/// `Ty::List(Ty::Enum)` prop coercion (`Gallery(kinds=["a", "b"])`), and
/// enum-to-string (`Ty::Text`) prop coercion preserve all branches instead of
/// locking to the `else` branch.
#[test]
fn univ_8327_enum_comparison_and_list_text_coercions_preserve_all_branches() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  state mode: enum<"a", "b"> = "a"

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(mode=mode)

component Tile
  props
    url: string
  view
    image url width=100 height=100 fit="cover"

component LabelTile
  props
    name: string
  view
    image (name == "a" ? "assets/a.png" : "assets/b.png") width=100 height=100 fit="cover"

component Gallery
  props
    kinds: enum<"a", "b">[]
  view
    column
      for choice in kinds key=choice
        image (choice == "a" ? "assets/a.png" : "assets/b.png") width=80 height=80 fit="cover"

component Home
  props
    mode: enum<"a", "b">
  view
    column
      Tile(url=(mode == "a" ? "assets/a.png" : "assets/b.png"))
      LabelTile(name=mode)
      Gallery(kinds=["a", "b"])
"#;
    let files = [("main.pr", source)];
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 120, height: 120 }, bytes: 1024 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 120, height: 120 }, bytes: 1024 },
    ];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    for comp_name in ["Tile", "LabelTile", "Gallery"] {
        let comp = checked
            .components
            .iter()
            .find(|c| c.name.text == comp_name)
            .unwrap_or_else(|| panic!("missing {comp_name}"));
        fn find_image_choices<'a>(nodes: &'a [primer_compile::checked::ViewNode]) -> Vec<&'a str> {
            let mut out = Vec::new();
            for node in nodes {
                match node {
                    primer_compile::checked::ViewNode::Element(el) => {
                        if let Some(choices) = &el.picture_choices {
                            for c in &choices.choices {
                                out.push(c.picture.path.as_str());
                            }
                        } else if let Some(pic) = &el.picture {
                            out.push(pic.path.as_str());
                        }
                        out.extend(find_image_choices(&el.children));
                    }
                    primer_compile::checked::ViewNode::For(rows) => {
                        out.extend(find_image_choices(&rows.body));
                    }
                    _ => {}
                }
            }
            out
        }
        let paths = find_image_choices(&comp.view);
        assert!(
            paths.contains(&"assets/a.png") && paths.contains(&"assets/b.png"),
            "{comp_name} must preserve both assets/a.png and assets/b.png branches, got {paths:?}"
        );
    }
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "all three components resolve statically with zero runtime ImageAsset fallback"
    );
}

/// UNIV-8327 (P2 #5): top-level `preview` component uses participate in
/// `collect_media_props` so a preview passing `"assets/b.png"` is never
/// dropped when production view only passes `"assets/a.png"`.
#[test]
fn univ_8327_preview_prop_uses_prevent_over_specialization() {
    let main = r#"use Card from "card"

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
      Home

component Home
  view
    column
      Card(src="assets/a.png")
"#;
    let card = r#"preview "B"
  Card(src="assets/b.png")

component Card
  props
    src: string
  view
    image src width=160 height=120 fit="cover"
"#;
    let files = [("main.pr", main), ("card.pr", card)];
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 160, height: 120 }, bytes: 1024 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 160, height: 120 }, bytes: 1024 },
    ];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let card_comp = checked
        .components
        .iter()
        .find(|c| c.name.text == "Card")
        .expect("Card component");
    let primer_compile::checked::ViewNode::Element(img) = &card_comp.view[0] else {
        panic!("expected image element in Card");
    };
    assert!(img.picture.is_none(), "Card must NOT over-specialize to a single static picture");
    let choices = img.picture_choices.as_ref().expect("Card must emit picture_choices for both production and preview");
    let paths: Vec<&str> = choices.choices.iter().map(|c| c.picture.path.as_str()).collect();
    assert!(
        paths.contains(&"assets/a.png") && paths.contains(&"assets/b.png"),
        "Card choices must include both production and preview assets: {paths:?}"
    );
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains(&"assets/a.png") && bundled.contains(&"assets/b.png"), "both bundled: {bundled:?}");
}

/// UNIV-8327 (P2 #6): overflowing `MAX_PROP_CANDIDATES` (64) with 65 distinct
/// publish-time `picture(...)` addresses (40 from `ra` + 25 from `rb`) degrades
/// `Tile.url` to runtime `ImageAsset` while STILL registering all 65 generated
/// pictures in `scene.assets` so `primer-folder::publication` bundles them.
#[test]
fn univ_8327_overflowing_prop_candidates_still_bundles_generated_media_steps() {
    let source = r#"use picture, Picture from "nuxie/media"

routes nav
  home "/"

event client opened()

source make_a(a: enum<"a0", "a1", "a2", "a3", "a4">, b: enum<"b0", "b1", "b2", "b3", "b4", "b5", "b6", "b7">): Picture  needs server
  let p = picture(model="xai/grok-imagine-image-2.0", prompt=`tile A ${a} ${b}`)
  p

source make_b(a: enum<"a0", "a1", "a2", "a3", "a4">, c: enum<"c0", "c1", "c2", "c3", "c4">): Picture  needs server
  let p = picture(model="xai/grok-imagine-image-2.0", prompt=`tile B ${a} ${c}`)
  p

component App
  state a: enum<"a0", "a1", "a2", "a3", "a4"> = "a0"
  state b: enum<"b0", "b1", "b2", "b3", "b4", "b5", "b6", "b7"> = "b0"
  state c: enum<"c0", "c1", "c2", "c3", "c4"> = "c0"
  resource ra = make_a(a=a, b=b)
  resource rb = make_b(a=a, c=c)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home(u1=ra.address, u2=rb.address)

component Tile
  props
    url: string
  view
    image url width=40 height=40 fit="cover"

component Home
  props
    u1: string
    u2: string
  view
    column
      Tile(url=u1)
      Tile(url=u2)
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(checked.media_steps.len(), 65, "all 65 generated pictures discovered (40 + 25)");
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "65-candidate overflow falls back to runtime ImageAsset"
    );
    let bundled: std::collections::HashSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    for step in &checked.media_steps {
        assert!(
            bundled.contains(step.address.as_str()),
            "overflowed generated picture {} must remain bundled in scene.assets",
            step.address
        );
    }
}

/// UNIV-8327 (P1 #3 & P1 #4): indexed O(1) prop/attribute, shape-field, and
/// folder-asset lookups handle large prop counts and large asset catalogs
/// cleanly within work limits.
#[test]
fn univ_8327_indexed_prop_and_asset_lookups_handle_large_catalogs() {
    let mut asset_paths: Vec<String> = (0..200).map(|i| format!("assets/pic_{i:03}.png")).collect();
    asset_paths.sort();
    let folder_assets: Vec<Asset<'_>> = asset_paths
        .iter()
        .map(|p| Asset { path: p.as_str(), kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 })
        .collect();

    let mut source = String::from(
        r#"routes nav
  home "/"

event client opened()

shape Pack
"#,
    );
    for i in 0..24 {
        source.push_str(&format!("  f{i}: string\n"));
    }
    source.push_str(
        r#"
component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Grid
  props
"#,
    );
    for i in 0..24 {
        source.push_str(&format!("    p{i}: string\n"));
    }
    source.push_str("    pack: Pack\n  view\n    column\n");
    for i in 0..24 {
        source.push_str(&format!("      image p{i} width=32 height=32 fit=\"cover\"\n"));
    }
    source.push_str("      image pack.f23 width=32 height=32 fit=\"cover\"\n");
    source.push_str("component Home\n  view\n    column\n      Grid\n");
    for i in 0..24 {
        source.push_str(&format!("        p{i}=\"assets/pic_{i:03}.png\"\n"));
    }
    source.push_str("        pack=Pack(");
    for i in 0..24 {
        if i > 0 {
            source.push_str(", ");
        }
        let idx = 100 + i;
        source.push_str(&format!("f{i}=\"assets/pic_{idx:03}.png\""));
    }
    source.push_str(")\n");

    let files = [("main.pr", source.as_str())];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/pic_123.png")),
        "pack.f23 resolved via indexed shape + asset lookup"
    );
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "all 25 images resolved statically"
    );
}

/// UNIV-8327 (r3 P1 #1): `coerce_syn_binary_operands` recurses into `List` and
/// `Record` (`shape`) operands so `kinds == ["a"]` (where `kinds: enum<"a", "b">[]`)
/// and `choice == Choice(kind="a")` evaluate `true` during prop collection and
/// specialize downstream `Tile(url=...)` to `"assets/a.png"` instead of `"assets/b.png"`.
#[test]
fn univ_8327_list_and_shape_enum_equality_coerces_nested_elements_for_media_props() {
    let source = r#"routes nav
  home "/"

event client opened()

shape Choice
  kind: enum<"a", "b">

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Gallery(kinds=["a"], choice=Choice(kind="a"))

component Gallery
  props
    kinds: enum<"a", "b">[]
    choice: Choice
  view
    column
      Tile(url=(kinds == ["a"] ? "assets/a.png" : "assets/b.png"))
      Tile(url=(choice == Choice(kind="a") ? "assets/a.png" : "assets/b.png"))

component Tile
  props
    url: string
  view
    column
      image url width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/a.png"), "true branch assets/a.png must be bundled: {bundled:?}");
    assert!(!bundled.contains("assets/b.png"), "false branch assets/b.png must not be selected: {bundled:?}");
    assert!(
        !host
            .plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "specialized Tile must resolve statically"
    );
}

/// UNIV-8327 (r3 P1 #2): enum member lookup during prop coercion uses the O(1)
/// hashed `set.values` map with byte-charged metering rather than scanning
/// `set.members` linearly.
#[test]
fn univ_8327_large_shared_prefix_enum_coercion_stays_within_work_budget() {
    let prefix = "p".repeat(60);
    let members: Vec<String> = (0..120).map(|i| format!("{prefix}_{i:03}")).collect();
    let enum_list = members
        .iter()
        .map(|m| format!("\"{m}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let last = members.last().expect("last member");
    let source = format!(
        r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Gallery(kind="{last}")

component Gallery
  props
    kind: enum<{enum_list}>
  view
    column
      Tile(url=(kind == "{last}" ? "assets/a.png" : "assets/b.png"))

component Tile
  props
    url: string
  view
    column
      image url width=64 height=64 fit="cover"
"#
    );
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source.as_str())];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/a.png")),
        "enum coercion matched last member and selected assets/a.png"
    );
    assert!(
        !host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/b.png")),
        "false branch assets/b.png was not selected"
    );
}

/// UNIV-8327 (r3 P2 #3): when a preview URL forces `Card`'s `image src` onto
/// runtime `ImageAsset`, production folder pictures passed to `Card` remain
/// bundled in `scene.assets` (while unreferenced folder pictures are omitted).
#[test]
fn univ_8327_preview_url_runtime_fallback_retains_production_folder_picture() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Card(src="assets/a.png")

component Card
  props
    src: string
  view
    column
      image src id="card_pic" width=64 height=64 fit="cover"

preview "Remote"
  Card(src="https://example.com/b.png")
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/unused.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "preview URL triggers runtime ImageAsset fallback"
    );
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        bundled.contains("assets/a.png"),
        "production folder picture assets/a.png must stay bundled in scene.assets: {bundled:?}"
    );
    assert!(
        !bundled.contains("assets/unused.png"),
        "unreferenced folder picture must not be bundled: {bundled:?}"
    );
}

/// UNIV-8327 (r3 P2 #4): `folder_pictures` retains the first (least) row when
/// duplicate asset rows share the same path, matching `asset_row`.
#[test]
fn univ_8327_duplicate_folder_picture_asset_rows_keep_first_row() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Card(src="assets/a.png")

component Card
  props
    src: string
  view
    column
      image src id="card_pic" width=64 height=64 fit="cover"
"#;
    // Duplicate path: the smaller valid row sorts first and must win over the oversized duplicate.
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/a.png")),
        "first valid duplicate row was kept and bundled"
    );
}

/// UNIV-8327 (r4 P2): an unshown `text "assets/large.png"` literal matching an
/// oversized folder picture does NOT trigger `asset.too_large` and does NOT
/// bundle `"assets/large.png"` even when another component falls back to a
/// runtime `ImageAsset`, while production `Card(src="assets/a.png")` paired
/// with a preview URL still bundles `"assets/a.png"`.
#[test]
fn univ_8327_unshown_text_matching_oversized_folder_picture_is_ignored_on_runtime_image() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text "assets/large.png"
      Card(src="assets/a.png")

component Card
  props
    src: string
  view
    column
      image src id="card_pic" width=64 height=64 fit="cover"

preview "Remote"
  Card(src="https://example.com/b.png")
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("unshown text literal must not trigger asset.too_large:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        host.plan
            .tables()
            .binding_targets
            .iter()
            .any(|t| t.kind == primer_plan::property::ValueKind::ImageAsset),
        "preview URL triggers runtime ImageAsset fallback"
    );
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        bundled.contains("assets/a.png"),
        "production folder picture assets/a.png must stay bundled: {bundled:?}"
    );
    assert!(
        !bundled.contains("assets/large.png"),
        "unshown text literal assets/large.png must not be bundled: {bundled:?}"
    );
}

/// UNIV-8327 (r5 P2 #1): when a production prop argument falls back to dynamic
/// propagation (state, dynamic derive, helper function call), folder pictures
/// from all three sources remain bundled in `scene.assets`.
#[test]
fn univ_8327_r5_dynamic_prop_fallback_follows_state_derive_and_helper_call() {
    let source = r#"routes nav
  home "/"

event client opened()

fn pick_img(x: string): string =
  x == "" ? "assets/from_fn.png" : x

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state src: string = "assets/from_state.png"
  derive chosen = src == "" ? "assets/from_derive.png" : src
  view
    column
      Card(src=src)
      Card(src=chosen)
      Card(src=pick_img(src))

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/from_state.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/from_derive.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/from_fn.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/unused.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/from_state.png"), "state picture must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/from_derive.png"), "derive picture must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/from_fn.png"), "helper-call picture must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/unused.png"), "unused picture must be omitted: {bundled:?}");
}

/// UNIV-8327 (r5 P2 #2): dynamic `for` loop items (`state urls: string[] = [...]`)
/// retain loop-source provenance for both direct `image url` and prop-forwarded
/// `Card(src=url)`.
#[test]
fn univ_8327_r5_dynamic_loop_retains_loop_source_provenance() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state urls: string[] = ["assets/loop_a.png", "assets/loop_b.png"]
  state card_urls: string[] = ["assets/loop_prop.png"]
  view
    column
      for url in urls key=url
        image url width=64 height=64 fit="cover"
      for url in card_urls key=url
        Card(src=url)

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/loop_a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/loop_b.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/loop_prop.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/unused.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/loop_a.png"), "loop_a.png must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/loop_b.png"), "loop_b.png must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/loop_prop.png"), "loop_prop.png must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/unused.png"), "unused.png must be omitted: {bundled:?}");
}

/// UNIV-8327 (r5 P2 #3): state-assignment follower tracks action `let` locals
/// (`Read::Let`) and action parameters (`Step::Action`) accurately without
/// misreading an action parameter as an enclosing view `for`-loop row item.
#[test]
fn univ_8327_r5_action_let_and_params_track_state_assignments_accurately() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state src: string = ""
  action pick_let
    let chosen = "assets/from_let.png"
    src = chosen
  action apply(url: string)
    src = url
  action pick_param
    apply("assets/from_param.png")
  view
    column
      for label in ["assets/large.png"] key=label
        column
          text label
          image src width=64 height=64 fit="cover"
      button press=pick_let
        text "Let"
      button press=pick_param
        text "Param"
"#;
    let folder_assets = [
        Asset { path: "assets/from_let.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/from_param.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("action param must not misread enclosing view loop item:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/from_let.png"), "action let picture must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/from_param.png"), "action param picture must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "unrelated loop text assets/large.png must not be bundled: {bundled:?}");
}

/// UNIV-8327 (r5 P2 #4): preview-only oversized `assets/large.png` passed to a
/// wrapper component must NOT leak via preview-inclusive `media_props` into the
/// child's production `prop_folder_pictures` set or cause a false `asset.too_large`.
#[test]
fn univ_8327_r5_preview_oversized_picture_does_not_leak_through_wrapper_into_production() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      Wrapper(src="assets/small.png")

component Wrapper
  props
    src: string
  view
    column
      Child(src=src)

component Child
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"

preview "Big"
  Wrapper(src="assets/large.png")

preview "Remote"
  Child(src="https://example.com/remote.png")
"#;
    let folder_assets = [
        Asset { path: "assets/small.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("preview-only oversized wrapper prop must not cause asset.too_large:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/small.png"), "production small.png must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "preview-only large.png must not leak into production: {bundled:?}");
}

/// UNIV-8327 (r5 P2 #5): a 34-hop forwarding chain declared in reverse order
/// converges completely without being truncated at 32 passes (both for static
/// specialization and for runtime-fallback folder picture retention).
#[test]
fn univ_8327_r5_deep_34_hop_wrapper_chain_propagates_without_32_pass_truncation() {
    let hops = 34usize;
    let mut source = String::from(
        "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      Hop0(src=\"assets/deep.png\")\n\n",
    );
    // Declare in reverse order (Hop34 first, Hop0 last) to exercise worst-case
    // propagation across >32 hops.
    source.push_str(&format!(
        "component Hop{hops}\n  props\n    src: string\n  view\n    column\n      image src width=64 height=64 fit=\"cover\"\n\n"
    ));
    for i in (0..hops).rev() {
        let next = i + 1;
        source.push_str(&format!(
            "component Hop{i}\n  props\n    src: string\n  view\n    Hop{next}(src=src)\n\n"
        ));
    }
    source.push_str(&format!(
        "preview \"Remote\"\n  Hop{hops}(src=\"https://example.com/r.png\")\n"
    ));
    let folder_assets = [Asset {
        path: "assets/deep.png",
        kind: AssetKind::Picture { width: 64, height: 64 },
        bytes: 256,
    }];
    let files = [("main.pr", source.as_str())];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    // `primer-plan` caps emitted component nesting at `MAX_VIEW_DEPTH` (32), so
    // assert directly on `checked.runtime_folder_pictures` that `collect_media_props`
    // propagated `"assets/deep.png"` all the way through all 34 hops.
    assert!(
        checked.runtime_folder_pictures.iter().any(|p| p.path == "assets/deep.png"),
        "assets/deep.png must propagate through all 34 hops without 32-pass truncation: {:?}",
        checked.runtime_folder_pictures
    );

    // Also verify a 34-hop chain without preview converges `media_props` all
    // the way to static `img.picture = Some("assets/deep.png")` on `Hop34`.
    let static_source = source
        .split("preview \"Remote\"")
        .next()
        .expect("static source");
    let static_files = [("main.pr", static_source)];
    let static_checked = check_in_with_media(&static_files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&static_files)));
    let leaf = static_checked
        .components
        .iter()
        .find(|c| c.name.text == format!("Hop{hops}"))
        .expect("Hop34 component");
    let primer_compile::checked::ViewNode::Element(col) = &leaf.view[0] else {
        panic!("expected column in Hop{hops}");
    };
    let primer_compile::checked::ViewNode::Element(img) = &col.children[0] else {
        panic!("expected image in Hop{hops}");
    };
    assert_eq!(
        img.picture.as_ref().map(|p| p.path.as_str()),
        Some("assets/deep.png"),
        "static 34-hop chain must converge media_props to Hop{hops} without 32-pass truncation"
    );
}

/// UNIV-8327 (r5 P2 #6): `collect_media_props` uses deterministic `BTreeMap`
/// iteration so metered `Work { spent, budget }` is identical across repeated
/// checks.
#[test]
fn univ_8327_r5_collect_media_props_meter_work_is_deterministic() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state dyn_url: string = "assets/d.png"
  view
    column
      WrapA(p1="assets/a.png", p2="assets/b.png", p3=dyn_url)
      WrapB(p1="assets/c.png", p2="assets/a.png")

component WrapA
  props
    p1: string
    p2: string
    p3: string
  view
    column
      Leaf(a=p1, b=p2, c=p3)

component WrapB
  props
    p1: string
    p2: string
  view
    column
      Leaf(a=p1, b=p2, c="assets/b.png")

component Leaf
  props
    a: string
    b: string
    c: string
  view
    column
      image a width=64 height=64 fit="cover"
      image b width=64 height=64 fit="cover"
      image c width=64 height=64 fit="cover"

preview "P"
  Leaf(a="https://example.com/x.png", b="assets/a.png", c="assets/c.png")
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/c.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/d.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
    ];
    let files = [("main.pr", source)];
    let (first_res, first_work) = primer_compile::check_with_work_in_media(&files, &folder_assets, &[], &[], "main");
    first_res.unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    for run in 1..8 {
        let (res, work) = primer_compile::check_with_work_in_media(&files, &folder_assets, &[], &[], "main");
        res.unwrap_or_else(|refused| panic!("run {run}: {}", refused.text(&files)));
        assert_eq!(work, first_work, "run {run} work count must match deterministically");
    }
}

/// UNIV-8327 (r6 P2 #1): a preview-only wrapper with a finite enum prop
/// forwarding to a shared child has Bottom (`None`), not Top (`Dynamic`), in
/// `prod_media_props`, so its enum domain (containing oversized `assets/large.png`)
/// must NOT expand into production and cause a false `asset.too_large`.
#[test]
fn univ_8327_r6_preview_only_wrapper_finite_enum_prop_does_not_expand_into_production() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      Child(src="assets/small.png")

component Wrapper
  props
    src: enum<"assets/large.png", "https://example.com/r.png">
  view
    column
      Child(src=src)

component WrapperDerive
  props
    src: enum<"assets/large.png", "https://example.com/r.png">
  derive chosen = src
  view
    column
      Child(src=chosen)

component Child
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"

preview "Remote"
  Wrapper(src="https://example.com/r.png")

preview "RemoteDerive"
  WrapperDerive(src="https://example.com/r.png")
"#;
    let folder_assets = [
        Asset { path: "assets/small.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("preview-only enum wrapper must not expand into production:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/small.png"), "production small.png must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "preview-only enum member large.png must not leak into production: {bundled:?}");
}

/// UNIV-8327 (r6 P2 #2): dynamic loop provenance threads field-projection paths
/// (`row.url`), descending only into `Row.url` and ignoring unrelated shape
/// fields like `Row.label` (`"assets/large.png"`), both for direct `image row.url`
/// and when forwarded through a component prop `Card(src=row.url)`.
#[test]
fn univ_8327_r6_dynamic_loop_field_projection_ignores_unrelated_shape_fields() {
    let source = r#"routes nav
  home "/"

event client opened()

shape Row
  url: string
  label: string

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state rows: Row[] = [Row(url="assets/good.png", label="assets/large.png"), Row(url="https://example.com/r.png", label="assets/large.png")]
  view
    column
      for row in rows key=row.url
        column
          image row.url width=64 height=64 fit="cover"
          text row.label
          Card(src=row.url)

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/good.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("unrelated shape field label must not trigger asset.too_large:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/good.png"), "projected row.url good.png must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "unrelated row.label large.png must not be bundled: {bundled:?}");
}

/// UNIV-8327 (r6 P2 #3): 256 shallow wrappers passing the same string prop to
/// one leaf component converge via O(1) incremental monotone joins without
/// O(N^2) contributor rescans or exhausting the linear compile meter budget.
#[test]
fn univ_8327_r6_256_shallow_wrappers_calling_one_leaf_stay_within_work_budget() {
    let wrappers = 256usize;
    let mut source = String::from(
        "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n",
    );
    for i in 0..wrappers {
        source.push_str(&format!("      W{i}(src=\"assets/a.png\")\n"));
    }
    source.push('\n');
    for i in 0..wrappers {
        source.push_str(&format!(
            "component W{i}\n  props\n    src: string\n  view\n    Leaf(src=src)\n\n"
        ));
    }
    source.push_str(
        "component Leaf\n  props\n    src: string\n  view\n    column\n      image src width=64 height=64 fit=\"cover\"\n\npreview \"Remote\"\n  Leaf(src=\"https://example.com/r.png\")\n",
    );
    let folder_assets = [Asset {
        path: "assets/a.png",
        kind: AssetKind::Picture { width: 64, height: 64 },
        bytes: 256,
    }];
    let files = [("main.pr", source.as_str())];
    let (res, work) = check_with_work_in_media(&files, &folder_assets, &[], &[], "main");
    let checked = res.unwrap_or_else(|refused| panic!("256 shallow wrappers must stay within budget:\n{}", refused.text(&files)));
    assert!(
        work.spent < work.budget,
        "256 shallow wrappers must not exhaust meter budget: spent={} budget={}",
        work.spent,
        work.budget
    );
    assert!(
        checked.runtime_folder_pictures.iter().any(|p| p.path == "assets/a.png"),
        "assets/a.png must stay retained across all 256 wrappers: {:?}",
        checked.runtime_folder_pictures
    );
}

/// UNIV-8327 (r7 P2 #1): helper-result field projections (`row.url` on
/// `for row in make_rows(src)`) follow function parameters through the active
/// call frame with the remaining projection (`[]`), retaining `"assets/good.png"`
/// passed via `src` while ignoring unrelated fields like `"assets/large.png"`.
#[test]
fn univ_8327_r7_helper_result_projection_follows_function_parameters() {
    let source = r#"routes nav
  home "/"

event client opened()

shape Row
  url: string
  label: string

fn wrap_url(u: string): string =
  u

fn make_rows(x: string): Row[] =
  [Row(url=wrap_url(x), label="assets/large.png"), Row(url="https://example.com/r.png", label="assets/large.png")]

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state src: string = "assets/good.png"
  state card_src: string = "assets/good_prop.png"
  view
    column
      for row in make_rows(src) key=row.url
        column
          image row.url width=64 height=64 fit="cover"
          text row.label
      for row in make_rows(card_src) key=row.url
        Card(src=row.url)

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/good.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/good_prop.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("helper-result projection must retain param pictures without pulling label:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/good.png"), "direct helper param picture must stay bundled: {bundled:?}");
    assert!(bundled.contains("assets/good_prop.png"), "prop-forwarded helper param picture must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "unrelated label field large.png must not be bundled: {bundled:?}");
}

/// UNIV-8327 (r7 P2 #2): dynamic shape/list props (`Gallery(rows=rows)`) keep
/// per-field-path folder pictures so projecting `row.url` inside `Gallery` (and
/// through a multi-hop wrapper `Wrapper(rows=rows)`) retains `assets/good.png`
/// without pulling unrelated `Row.label` (`"assets/large.png"`).
#[test]
fn univ_8327_r7_dynamic_shape_prop_preserves_field_projection() {
    let source = r#"routes nav
  home "/"

event client opened()

shape Row
  url: string
  label: string

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state rows: Row[] = [Row(url="https://example.com/r.png", label="assets/large.png"), Row(url="assets/good.png", label="assets/large.png")]
  view
    column
      Wrapper(rows=rows)

component Wrapper
  props
    rows: Row[]
  view
    Gallery(rows=rows)

component Gallery
  props
    rows: Row[]
  view
    column
      for row in rows key=row.url
        column
          image row.url width=64 height=64 fit="cover"
          text row.label
          Card(src=row.url)

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/good.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/large.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("dynamic shape prop must not leak Row.label into Row.url:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/good.png"), "projected dynamic prop row.url good.png must stay bundled: {bundled:?}");
    assert!(!bundled.contains("assets/large.png"), "unrelated dynamic prop row.label large.png must not be bundled: {bundled:?}");
}

/// UNIV-8327 (r7 P2 #3): 256 optional-prop wrappers initially seeded with `none`
/// (omitted `opt`) and later supplied `some("assets/a.png")` treat unreachable
/// `case some(x)` arms as Bottom rather than `Dynamic`, growing monotonically
/// without shrinking `Dynamic -> Known` or triggering O(N^2) contributor rescans.
#[test]
fn univ_8327_r7_256_optional_prop_wrappers_stay_monotone_within_work_budget() {
    let wrappers = 256usize;
    let mut source = String::from(
        "routes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n",
    );
    // Home seeds all 256 wrappers with omitted `opt` (`none`) first, and also
    // invokes `LateCaller` (declared AFTER all `W0..W255` so its component ID
    // pops from `dirty` after all 256 `W*` have already been scanned once).
    for i in 0..wrappers {
        source.push_str(&format!("      W{i}(opt=none)\n"));
    }
    source.push_str("      LateCaller\n\n");
    for i in 0..wrappers {
        source.push_str(&format!(
            "component W{i}\n  props\n    opt: option<string>\n  view\n    column\n      match opt\n        case some(x)\n          Leaf(src=x)\n        case none\n          text \"none\"\n\n"
        ));
    }
    source.push_str("component LateCaller\n  view\n    column\n");
    for i in 0..wrappers {
        source.push_str(&format!("      W{i}(opt=some(\"assets/a.png\"))\n"));
    }
    source.push_str(
        "\ncomponent Leaf\n  props\n    src: string\n  view\n    column\n      image src width=64 height=64 fit=\"cover\"\n\npreview \"Remote\"\n  Leaf(src=\"https://example.com/r.png\")\n",
    );
    let folder_assets = [Asset {
        path: "assets/a.png",
        kind: AssetKind::Picture { width: 64, height: 64 },
        bytes: 256,
    }];
    let files = [("main.pr", source.as_str())];
    let (res, work) = check_with_work_in_media(&files, &folder_assets, &[], &[], "main");
    let checked = res.unwrap_or_else(|refused| {
        panic!("256 optional-prop wrappers must stay within budget:\n{}", refused.text(&files))
    });
    assert!(
        work.spent < work.budget,
        "256 optional-prop wrappers must not exhaust meter budget: spent={} budget={}",
        work.spent,
        work.budget
    );
    assert!(
        checked.runtime_folder_pictures.iter().any(|p| p.path == "assets/a.png"),
        "assets/a.png must stay retained across all 256 optional wrappers: {:?}",
        checked.runtime_folder_pictures
    );
}

/// UNIV-8327 (r8 P2 #1): a 22-helper diamond (`f_k(x) = true ? f_{k-1}(x) : f_{k-1}(x)`)
/// uses memoized `(fn_idx, proj)` summaries so work stays linear instead of
/// blowing up exponentially (2^22) into `limit.work`.
#[test]
fn univ_8327_r8_22_helper_diamond_converges_in_linear_work() {
    let mut source = String::from("routes nav\n  home \"/\"\n\nevent client opened()\n\n");
    source.push_str("fn f0(x: string): string =\n  x\n\n");
    for k in 1..=22 {
        let prev = k - 1;
        source.push_str(&format!(
            "fn f{k}(x: string): string =\n  true ? f{prev}(x) : f{prev}(x)\n\n"
        ));
    }
    source.push_str(
        r#"component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state src: string = "assets/a.png"
  view
    column
      image f22(src) width=64 height=64 fit="cover"
      Card(src=f22(src))

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#,
    );
    let folder_assets = [Asset {
        path: "assets/a.png",
        kind: AssetKind::Picture { width: 64, height: 64 },
        bytes: 256,
    }];
    let files = [("main.pr", source.as_str())];
    let (res, work) = check_with_work_in_media(&files, &folder_assets, &[], &[], "main");
    let checked = res.unwrap_or_else(|refused| {
        panic!("22-helper diamond must stay within budget:\n{}", refused.text(&files))
    });
    assert!(
        work.spent < work.budget,
        "22-helper diamond must converge in linear work: spent={} budget={}",
        work.spent,
        work.budget
    );
    assert!(
        checked.runtime_folder_pictures.iter().any(|p| p.path == "assets/a.png"),
        "assets/a.png must stay retained through 22-helper diamond: {:?}",
        checked.runtime_folder_pictures
    );
}

/// UNIV-8327 (r8 P2 #2): a 35-helper forwarding chain `f0..f34` exceeds the
/// former `MAX_EVAL_DEPTH = 32` cutoff yet still retains `"assets/a.png"` via
/// iterative memoized `(fn_idx, proj)` summaries (both directly and through
/// `Card(src=f34(src))`).
#[test]
fn univ_8327_r8_35_helper_forwarding_chain_retains_folder_picture() {
    let mut source = String::from("routes nav\n  home \"/\"\n\nevent client opened()\n\n");
    source.push_str("fn f0(x: string): string =\n  x\n\n");
    for k in 1..=34 {
        let prev = k - 1;
        source.push_str(&format!("fn f{k}(x: string): string =\n  f{prev}(x)\n\n"));
    }
    source.push_str(
        r#"component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state src: string = "assets/a.png"
  view
    column
      Card(src=f34(src))

component Card
  props
    src: string
  view
    column
      image src width=64 height=64 fit="cover"
"#,
    );
    let folder_assets = [Asset {
        path: "assets/a.png",
        kind: AssetKind::Picture { width: 64, height: 64 },
        bytes: 256,
    }];
    let files = [("main.pr", source.as_str())];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("35-helper chain must compile cleanly:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        bundled.contains("assets/a.png"),
        "assets/a.png must stay bundled across 35-helper chain: {bundled:?}"
    );
}

/// UNIV-8327 (r8 P2 #3): a component whose sole call site was pruned as
/// unreachable (`if false`, empty `for`, or `none`-only `case some`) is not in
/// `media_reachable_components`, so its finite props (`boolean` / `enum`) are
/// Bottom rather than Top and must NOT expand oversized `assets/huge.png` into
/// a false `asset.too_large` refusal.
#[test]
fn univ_8327_r8_pruned_unreachable_component_does_not_expand_finite_domain() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      if false
        Card(flag=true)
      NoneWrapper(opt=none)

component NoneWrapper
  props
    opt: option<string>
  view
    column
      match opt
        case some(x)
          NoneCard(flag=true)
        case none
          text "none"

component Card
  props
    flag: boolean
  view
    column
      image (flag ? "assets/small.png" : "assets/huge.png") width=64 height=64 fit="cover"

component NoneCard
  props
    flag: boolean
  view
    column
      image (flag ? "assets/small.png" : "assets/huge.png") width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/small.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/huge.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("pruned unreachable component must not expand finite domain:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !bundled.contains("assets/huge.png"),
        "unreachable huge.png must not be bundled: {bundled:?}"
    );
}

/// UNIV-8327 (r9 P2 #1): constant expressions in an unreferenced component
/// (`canvas` `Input<Image>` and constant `image`) still resolve cleanly in
/// `resolve_media_images` while prop-dependent unreachable branches stay Bottom
/// and do not expand oversized `assets/huge.png`.
#[test]
fn univ_8327_r9_unreferenced_component_constant_canvas_and_image_still_resolve() {
    let art_script = r#"type Inputs = {
  art: Input<Image>,
}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    draw = draw,
  }
end
"#;
    let source = r#"use canvas from "nux/graphics"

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
      Home

component Home
  view
    column
      if false
        DeadPropCard(flag=true)

component UnreferencedCanvasAndImage
  view
    column
      canvas "scripts/art.luau" width=120 height=120 art=(true ? "assets/a.png" : "assets/a.png")
      image (true ? "assets/b.png" : "assets/b.png") width=64 height=64 fit="cover"

component DeadPropCard
  props
    flag: boolean
  view
    column
      image (flag ? "assets/a.png" : "assets/huge.png") width=64 height=64 fit="cover"
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/b.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/huge.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source), ("scripts/art.luau", art_script)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("constant canvas/image in unreferenced component must compile cleanly:\n{}", refused.text(&files)));
    let unref = checked
        .components
        .iter()
        .find(|c| c.name.text == "UnreferencedCanvasAndImage")
        .expect("UnreferencedCanvasAndImage component");
    let primer_compile::checked::ViewNode::Element(col) = &unref.view[0] else {
        panic!("expected column");
    };
    let primer_compile::checked::ViewNode::Element(img) = &col.children[1] else {
        panic!("expected image");
    };
    assert_eq!(
        img.picture.as_ref().map(|p| p.path.as_str()),
        Some("assets/b.png"),
        "constant image expression in unreferenced component must register its asset"
    );
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/a.png"), "canvas constant image asset must be bundled: {bundled:?}");
    assert!(bundled.contains("assets/b.png"), "constant image asset must be bundled: {bundled:?}");
    assert!(!bundled.contains("assets/huge.png"), "unreachable huge.png must not be bundled: {bundled:?}");
}

/// UNIV-8327 (r9 P2 #2): preview-only components retain runtime folder pictures
/// (`state src: string = "assets/a.png"` + `image src`) in `scene.assets` for
/// editor previews, while preview-only oversized pictures do not trigger false
/// production `asset.too_large` refusals.
#[test]
fn univ_8327_r9_preview_only_component_retains_runtime_folder_picture_without_prod_limit_refusal() {
    let source = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      text "hello"

component PreviewCard
  state src: string = "assets/a.png"
  view
    column
      image src width=64 height=64 fit="cover"

component PreviewHuge
  state src: string = "assets/huge.png"
  view
    column
      image src width=64 height=64 fit="cover"

preview "Card"
  PreviewCard

preview "Huge"
  PreviewHuge
"#;
    let folder_assets = [
        Asset { path: "assets/a.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 256 },
        Asset { path: "assets/huge.png", kind: AssetKind::Picture { width: 99_999, height: 99_999 }, bytes: 999_999_999 },
    ];
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &folder_assets, &[], &[], "main")
        .unwrap_or_else(|refused| panic!("preview-only runtime pictures must not trigger production asset.too_large:\n{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let bundled: std::collections::BTreeSet<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        bundled.contains("assets/a.png"),
        "preview-only component runtime picture assets/a.png must stay retained in scene.assets: {bundled:?}"
    );
}

#[test]
fn video_poster_uses_own_dimensions_and_bytes_for_picture_limits() {
    let source = "\
use video, Video from \"nuxie/media\"

source intro(): Video  needs server
  let clip = video(model=\"alibaba/happy-horse/v1.1/image-to-video\", prompt=\"waves\")
  clip

routes nav
  home \"/\"

event client opened()

component App
  resource clip = intro()
  on opened
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(src=clip.address, poster=clip.poster)

component Home
  props
    src: string
    poster: string
  view
    video src poster=poster width=320 height=180
";
    let files = [("main.pr", source)];
    let first = check_in_with_media(&files, &[], &[], &[], "main").unwrap();
    let step = &first.media_steps[0];
    let chosen = format!("sha256:{}", "a".repeat(64));

    // 8K video with a normal 1280x720 poster must PASS picture limits and use
    // the poster's own content-addressed path.
    let poster_path = format!(".nuxie/media/{}.jpg", "b".repeat(64));
    let ok_resolved = [ResolvedMedia {
        recipe: &step.recipe,
        chosen: &chosen,
        path: ".nuxie/media/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp4",
        width: 7680,
        height: 4320,
        bytes: 1_000_000,
        duration_ms: 0,
        poster: Some(primer_compile::ResolvedPoster {
            path: &poster_path,
            width: 1280,
            height: 720,
            bytes: 40_000,
        }),
    }];
    let ok_checked = check_in_with_media(&files, &[], &[], &ok_resolved, "main")
        .unwrap_or_else(|r| panic!("1280x720 poster on 8K video must pass picture limits:\n{}", r.text(&files)));
    assert_eq!(ok_checked.media_steps[0].poster.as_deref(), Some(poster_path.as_str()));

    // Oversized poster byte count must be REFUSED against picture limits.
    let huge_poster = [ResolvedMedia {
        poster: Some(primer_compile::ResolvedPoster {
            path: &poster_path,
            width: 1280,
            height: 720,
            bytes: 50_000_000,
        }),
        ..ok_resolved[0]
    }];
    let refused = check_in_with_media(&files, &[], &[], &huge_poster, "main")
        .expect_err("oversized poster byte count must be refused against picture limits");
    assert!(refused.refusals.iter().any(|r| r.id == "asset.too_large"), "{refused:?}");

    // Mixed runtime poster expression (`custom == "" ? clip.poster : custom`)
    // preserves the video step's poster dependency even when the clip currently
    // has no retained poster (`poster: None`).
    let mixed_source = r#"
use video, Video from "nuxie/media"

routes nav
  home "/"

event client opened()

source intro(): Video  needs server
  let made = video(model="alibaba/happy-horse/v1.1/image-to-video", prompt="Gentle ocean waves")
  made

component Root
  resource clip = intro()
  state custom = ""

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action set_custom
    custom = "https://example.com/custom.jpg"

  view
    for e in stack(nav) key=e.id
      Page(src=clip.address, poster=(custom == "" ? clip.poster : custom))

component Page
  props
    src: string
    poster: string
  view
    video src poster=poster width=320 height=180
"#;
    let mixed_files = [("main.pr", mixed_source)];
    let mixed_first = check_in_with_media(&mixed_files, &[], &[], &[], "main").unwrap();
    let mixed_step = &mixed_first.media_steps[0];
    let posterless = [ResolvedMedia {
        recipe: &mixed_step.recipe,
        chosen: &chosen,
        path: ".nuxie/media/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp4",
        width: 720,
        height: 1280,
        bytes: 500_000,
        duration_ms: 0,
        poster: None,
    }];
    let mixed_checked = check_in_with_media(&mixed_files, &[], &[], &posterless, "main").unwrap();
    assert!(
        mixed_checked.runtime_video_poster_steps.contains(&0),
        "mixed runtime poster expression must retain video step 0 poster dependency"
    );
    let emitted = emit_for_host(&mixed_checked, &mixed_files, &HEADER)
        .expect("emit mixed runtime poster");
    assert!(
        emitted.scene.assets.iter().any(|a| matches!(
            a,
            primer_plan::SceneAsset::Picture { path, .. }
            if path == ".nuxie/media/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp4.poster.jpg"
        )),
        "scene.assets must retain explicit poster dependency from mixed runtime expression: {:?}",
        emitted.scene.assets
    );
}

#[test]
fn model3d_media_discovery_chaining_and_resolved_views() {
    let scene_script = r#"
type Stage = {
  hero: Input<Model3d>,
}

function init(self: Stage, world: World3D): boolean
  local _ = self.hero
  return true
end

return function(): Scene3D<Stage>
  return {
    init = init,
  }
end
"#;
    let media_pr = r#"
use picture, model3d, Model3D from "nuxie/media"

shape TurnaroundRefs
  front_image_url: string

shape RigRefs
  model_url: string

shape RigSettings
  enable_animation: boolean

source hero_rig(): Model3D  needs server
  let front = picture(model="xai/grok-imagine-image-2.0", prompt="studio front view of a stylized brass compass")
  let mesh = model3d(model="tripo3d/h3.1/multiview-to-3d", references=TurnaroundRefs(front_image_url=front.address))
  let rigged = model3d(model="fal-ai/meshy/rigging", settings=RigSettings(enable_animation=true), references=RigRefs(model_url=mesh.address))
  rigged
"#;
    let source = r#"
use hero_rig from "media"
use model3d, scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource hero = hero_rig()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page(model=hero.address)

component Page
  props
    model: string

  view
    column gap=12
      model3d model id="hero-model" width=240 height=240
      scene3d "scenes/stage.luau" id="hero-scene" width=240 height=240 hero=model
"#;
    let files = [("main.pr", source), ("media.pr", media_pr), ("scenes/stage.luau", scene_script)];
    let discovered = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(discovered.media_steps.len(), 3);

    let front = &discovered.media_steps[0];
    let mesh = &discovered.media_steps[1];
    let rigged = &discovered.media_steps[2];
    assert_eq!(front.kind, primer_compile::MediaKind::Picture);
    assert_eq!(mesh.kind, primer_compile::MediaKind::Model3d);
    assert_eq!(rigged.kind, primer_compile::MediaKind::Model3d);
    assert_eq!(mesh.address, "media/hero/mesh.glb");
    assert_eq!(rigged.address, "media/hero/rigged.glb");
    assert_eq!(mesh.references.len(), 1);
    assert_eq!(mesh.references[0].field, "front_image_url");
    assert_eq!(mesh.references[0].from_step, front.key);
    assert_eq!(rigged.references.len(), 1);
    assert_eq!(rigged.references[0].field, "model_url");
    assert_eq!(rigged.references[0].from_step, mesh.key);
    assert_eq!(
        rigged.recipe,
        primer_compile::model3d_recipe(
            &rigged.model,
            &rigged.settings,
            rigged.prompt.as_deref(),
            &rigged.references,
        )
    );

    // Stand-in compile emits the deterministic `media/*.glb` scene asset cleanly.
    let standin_host = emit_for_host(&discovered, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        standin_host.scene.assets.iter().any(|asset| matches!(
            asset,
            primer_plan::SceneAsset::Model3d { path } if path == "media/hero/rigged.glb"
        )),
        "expected stand-in model3d asset in scene.assets: {:?}",
        standin_host.scene.assets
    );

    // Mismatched extension (.png for Model3d, .glb for Picture) must be ignored.
    let front_chosen = format!("sha256:{}", "1".repeat(64));
    let wrong_ext = [
        ResolvedMedia {
            recipe: &front.recipe,
            chosen: &front_chosen,
            path: ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.glb",
            width: 0,
            height: 0,
            bytes: 1024,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &rigged.recipe,
            chosen: &front_chosen,
            path: ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.png",
            width: 512,
            height: 512,
            bytes: 1024,
            duration_ms: 0,
            poster: None,
        },
    ];
    let ignored = check_in_with_media(&files, &[], &[], &wrong_ext, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(ignored.media_steps[0].chosen, None);
    assert_eq!(ignored.media_steps[2].chosen, None);

    // Resolving upstream picture changes downstream mesh & rigged recipe hashes,
    // and resolving the final `.glb` emits `.nuxie/media/<hash>.glb` in scene.assets.
    let front_ok = [ResolvedMedia {
        recipe: &front.recipe,
        chosen: &front_chosen,
        path: ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.png",
        width: 1024,
        height: 1024,
        bytes: 4096,
        duration_ms: 0,
        poster: None,
    }];
    let after_front = check_in_with_media(&files, &[], &[], &front_ok, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_ne!(after_front.media_steps[1].recipe, mesh.recipe);

    let mesh_chosen = format!("sha256:{}", "2".repeat(64));
    let mesh_ok = [
        front_ok[0],
        ResolvedMedia {
            recipe: &after_front.media_steps[1].recipe,
            chosen: &mesh_chosen,
            path: ".nuxie/media/2222222222222222222222222222222222222222222222222222222222222222.glb",
            width: 0,
            height: 0,
            bytes: 20_000,
            duration_ms: 0,
            poster: None,
        },
    ];
    let after_mesh = check_in_with_media(&files, &[], &[], &mesh_ok, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_ne!(after_mesh.media_steps[2].recipe, rigged.recipe);

    let rigged_chosen = format!("sha256:{}", "3".repeat(64));
    let rigged_path = ".nuxie/media/3333333333333333333333333333333333333333333333333333333333333333.glb";
    let all_ok = [
        mesh_ok[0],
        mesh_ok[1],
        ResolvedMedia {
            recipe: &after_mesh.media_steps[2].recipe,
            chosen: &rigged_chosen,
            path: rigged_path,
            width: 0,
            height: 0,
            bytes: 32_000,
            duration_ms: 0,
            poster: None,
        },
    ];
    let final_checked = check_in_with_media(&files, &[], &[], &all_ok, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(final_checked.media_steps[2].address, rigged_path);
    assert_eq!(final_checked.media_steps[2].chosen.as_deref(), Some(rigged_chosen.as_str()));
    let final_host = emit_for_host(&final_checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        final_host.scene.assets.iter().any(|asset| matches!(
            asset,
            primer_plan::SceneAsset::Model3d { path } if path == rigged_path
        )),
        "expected resolved .glb in scene.assets: {:?}",
        final_host.scene.assets
    );

    // Passing a `Model3D` record instead of `.address` must be refused with guidance.
    let bad_media = r#"
use model3d, Model3D from "nuxie/media"

source compass(): Model3D  needs server
  let mesh = model3d(model="tripo3d/h3.1/text-to-3d", prompt="brass compass")
  mesh
"#;
    let bad_source = r#"
use compass from "media"
use Model3D from "nuxie/media"
use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource hero = compass()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      BadPage(hero=hero)

component BadPage
  props
    hero: Model3D

  view
    model3d hero width=240 height=240
"#;
    let bad_files = [("main.pr", bad_source), ("media.pr", bad_media)];
    let refused = check_in_with_media(&bad_files, &[], &[], &[], "main")
        .expect_err("passing Model3D record directly to model3d tag must be refused");
    assert!(
        refused.refusals.iter().any(|r| r.message.contains("hero.address")),
        "expected hero.address guidance, got: {refused:?}"
    );

    // GLB-only project with no pictures/videos/generated media still resolves
    // static folder `.glb` paths forwarded through component props.
    let glb_only_source = r#"
use model3d from "nux/graphics"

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
      Page(model="models/car.glb")

component Page
  props
    model: string

  view
    model3d model width=240 height=240
"#;
    let glb_only_files = [("main.pr", glb_only_source)];
    let glb_only_assets = [Asset {
        path: "models/car.glb",
        kind: AssetKind::Model3d,
        bytes: 4096,
    }];
    let glb_only_checked = check_in(&glb_only_files, &glb_only_assets, &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&glb_only_files)));
    let glb_only_host = emit_for_host(&glb_only_checked, &glb_only_files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&glb_only_files)));
    assert!(
        glb_only_host.scene.assets.iter().any(|asset| matches!(
            asset,
            primer_plan::SceneAsset::Model3d { path } if path == "models/car.glb"
        )),
        "expected models/car.glb in GLB-only prop forwarding scene.assets: {:?}",
        glb_only_host.scene.assets
    );
}

#[test]
fn media_audio_level1_level2_recipes_nux_audio_bundling_and_unused_tracking() {
    let media_pr = r#"use audio, Audio, video, Video from "nuxie/media"

shape SfxSettings
  duration_seconds: number
  loop: boolean

shape VideoRef
  video_url: string

source sfx(prompt: string, seconds: number, loop: boolean): Audio  needs server
  let clip = audio(
    model="elevenlabs/sound-effects/v3",
    prompt=prompt,
    settings=SfxSettings(duration_seconds=seconds, loop=loop)
  )
  clip

source mood_sfx(mood: enum<"calm", "hype">): Audio  needs server
  let tone = mood == "calm" ? "soft ceramic chime" : "crisp celebratory sparkle"
  let clip = audio(
    model="elevenlabs/sound-effects/v3",
    prompt=tone,
    settings=SfxSettings(duration_seconds=0.8, loop=false)
  )
  clip

source foley_for_clip(): Audio  needs server
  let vid = video(model="xai/grok-imagine-video", prompt="wax seal melting")
  let foley = audio(
    model="fal-ai/mmaudio-v2",
    prompt="soft sizzling wax crack",
    references=VideoRef(video_url=vid.address)
  )
  foley
"#;
    let main_pr = r#"use audio from "nuxie/media"
use sfx, mood_sfx, foley_for_clip from "media"
use play_audio, stop_audio from "nux/audio"

routes nav
  home "/"

event client opened()

component App
  state mood: enum<"calm", "hype"> = "calm"
  state muted = false
  resource crack = sfx(prompt="crisp wax seal crack", seconds=0.8, loop=false)
  resource ambience = sfx(prompt="warm hearth embers", seconds=6.0, loop=true)
  resource chime = mood_sfx(mood=mood)
  resource foley = foley_for_clip()
  resource orphan = audio(model="elevenlabs/sound-effects/v3", prompt="never played")
  resource stop_only = sfx(prompt="stopped without play", seconds=0.5, loop=false)

  on opened
    open

  action open
    nav = push(nav, path("home"))
    if not muted
      play_audio(src=ambience.address, volume=0.35, loop=true)

  action tap_seal
    if not muted
      let clip = crack.address
      play_audio(src=clip, volume=0.95, pitch=1.05)
      play_audio(src=chime.address, volume=0.8)
      play_audio(src=foley.address)
      play_audio(src="sfx/folder_click.wav", volume=0.6)

  action play_branch(kind: enum<"soft", "hard">)
    let chosen = kind == "soft" ? "sfx/folder_click.wav" : crack.address
    play_audio(src=chosen)

  action toggle_mute
    muted = not muted
    if muted
      stop_audio(src=ambience.address)
      stop_audio(src=stop_only.address)
      stop_audio()

  view
    for e in stack(nav) key=e.id
      Home(tap_seal=tap_seal, toggle_mute=toggle_mute)

component Home
  props
    tap_seal: action
    toggle_mute: action

  view
    column
      button id="seal" press=tap_seal
        text "Break seal"
      button id="mute" press=toggle_mute
        text "Mute"
"#;
    let files = [("main.pr", main_pr), ("media.pr", media_pr)];
    let assets = [Asset {
        path: "sfx/folder_click.wav",
        kind: AssetKind::Audio,
        bytes: 2048,
    }];

    // 1. Discover all publish-time audio + chained upstream video steps.
    let discovered = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    // crack/clip, ambience/clip, chime/calm/clip, chime/hype/clip, foley/vid, foley/foley, orphan/clip, stop_only/clip
    assert_eq!(discovered.media_steps.len(), 8, "{:#?}", discovered.media_steps);
    let crack = discovered.media_steps.iter().find(|s| s.key == "crack/clip").expect("crack step");
    assert_eq!(crack.kind, primer_compile::MediaKind::Audio);
    assert_eq!(crack.address, "media/crack/clip.mp3");
    assert_eq!(crack.seconds, 0.0);
    assert_eq!(
        crack.recipe,
        primer_compile::audio_recipe(
            &crack.model,
            &crack.settings,
            crack.prompt.as_deref(),
            &crack.references
        )
    );
    let calm = discovered.media_steps.iter().find(|s| s.key == "chime/calm/clip").expect("calm step");
    let hype = discovered.media_steps.iter().find(|s| s.key == "chime/hype/clip").expect("hype step");
    assert_eq!(calm.kind, primer_compile::MediaKind::Audio);
    assert_eq!(hype.kind, primer_compile::MediaKind::Audio);
    assert_ne!(calm.recipe, hype.recipe);

    // 2. Unused-media tracking: played steps (including Level-2 & upstream video referenced by foley)
    //    are marked used; `orphan` and `stop_only` are flagged as unused.
    let host_standin = emit_for_host(&discovered, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let unused_keys: Vec<&str> = host_standin
        .unused_media_resources
        .iter()
        .map(|u| u.key.as_str())
        .collect();
    assert_eq!(
        unused_keys,
        vec!["orphan", "stop_only/clip"],
        "only unplayed audio steps must be marked unused: {:?}",
        host_standin.unused_media_resources
    );
    assert!(
        host_standin
            .warnings
            .warnings
            .iter()
            .filter(|w| w.id == "media.unused_resource")
            .count()
            == 2
    );

    // 3. `scene.assets` bundles all played audio assets (folder + Level-1 + Level-2 + foley)
    //    and `Plan::scene_screen_assets` includes `SceneAsset::Audio` even on a scriptless screen.
    let audio_paths: Vec<&str> = host_standin
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Audio { path } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    for expected in [
        "media/ambience/clip.mp3",
        "media/crack/clip.mp3",
        "media/chime/calm/clip.mp3",
        "media/chime/hype/clip.mp3",
        "media/foley/foley.mp3",
        "sfx/folder_click.wav",
    ] {
        assert!(
            audio_paths.contains(&expected),
            "expected `{expected}` in SceneAsset::Audio, got {audio_paths:?}"
        );
    }
    assert!(
        !audio_paths.contains(&"media/orphan.mp3")
            && !audio_paths.contains(&"media/stop_only/clip.mp3"),
        "unplayed audio must not be bundled: {audio_paths:?}"
    );
    let home_comp = host_standin.plan.route_component("home").expect("home route");
    let screen_ordinals = host_standin.plan.scene_screen_assets(home_comp, false);
    let screen_audio_count = screen_ordinals
        .iter()
        .filter(|&&ord| matches!(host_standin.plan.assets().get(ord), Some(primer_plan::SceneAsset::Audio { .. })))
        .count();
    assert_eq!(
        screen_audio_count,
        audio_paths.len(),
        "scriptless screen in declarative nux/audio plan must prefetch every SceneAsset::Audio"
    );

    // 4. ResolvedMedia extension checks: wrong ext (.png/.glb) is ignored for Audio,
    //    valid audio ext (.mp3) resolves address + duration_ms -> seconds, and
    //    resolving upstream video invalidates downstream foley audio recipe.
    let crack_chosen = format!("sha256:{}", "1".repeat(64));
    let vid_step = discovered.media_steps.iter().find(|s| s.key == "foley/vid").expect("foley vid");
    let foley_step = discovered.media_steps.iter().find(|s| s.key == "foley/foley").expect("foley audio");
    let vid_chosen = format!("sha256:{}", "2".repeat(64));
    let wrong_ext = [ResolvedMedia {
        recipe: &crack.recipe,
        chosen: &crack_chosen,
        path: ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.png",
        width: 512,
        height: 512,
        bytes: 4096,
        duration_ms: 850,
        poster: None,
    }];
    let ignored = check_in_with_media(&files, &assets, &[], &wrong_ext, "main").unwrap();
    let crack_ignored = ignored.media_steps.iter().find(|s| s.key == "crack/clip").unwrap();
    assert_eq!(crack_ignored.chosen, None, "PNG must not resolve an Audio media step");

    let resolved_path = ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.mp3";
    let ok_resolved = [
        ResolvedMedia {
            recipe: &crack.recipe,
            chosen: &crack_chosen,
            path: resolved_path,
            width: 0,
            height: 0,
            bytes: 12_800,
            duration_ms: 850,
            poster: None,
        },
        ResolvedMedia {
            recipe: &vid_step.recipe,
            chosen: &vid_chosen,
            path: ".nuxie/media/2222222222222222222222222222222222222222222222222222222222222222.mp4",
            width: 720,
            height: 1280,
            bytes: 40_000,
            duration_ms: 3_000,
            poster: None,
        },
    ];
    let resolved_checked = check_in_with_media(&files, &assets, &[], &ok_resolved, "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let crack_resolved = resolved_checked.media_steps.iter().find(|s| s.key == "crack/clip").unwrap();
    assert_eq!(crack_resolved.address, resolved_path);
    assert_eq!(crack_resolved.chosen.as_deref(), Some(crack_chosen.as_str()));
    assert_eq!(crack_resolved.seconds, 0.85);
    let vid_resolved = resolved_checked.media_steps.iter().find(|s| s.key == "foley/vid").unwrap();
    assert_eq!(vid_resolved.seconds, 3.0);
    let foley_after_vid = resolved_checked.media_steps.iter().find(|s| s.key == "foley/foley").unwrap();
    assert_ne!(
        foley_after_vid.recipe, foley_step.recipe,
        "upstream video revision change must invalidate downstream audio recipe"
    );
    let resolved_host = emit_for_host(&resolved_checked, &files, &HEADER).unwrap();
    assert!(
        resolved_host.scene.assets.iter().any(|a| matches!(
            a,
            primer_plan::SceneAsset::Audio { path } if path == resolved_path
        )),
        "expected resolved MP3 in scene.assets: {:?}",
        resolved_host.scene.assets
    );
}

#[test]
fn nux_audio_refuses_bare_audio_record_missing_non_audio_wrong_media_kind_and_dynamic_src() {
    let media_pr = r#"use audio, Audio, picture, Picture from "nuxie/media"

source sfx(): Audio  needs server
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt="crisp click")
  clip

source art(): Picture  needs server
  let still = picture(model="nano-banana-2", prompt="moonlit lake")
  still
"#;
    let folder_assets = [
        Asset {
            path: "assets/hero.png",
            kind: AssetKind::Picture { width: 100, height: 100 },
            bytes: 1024,
        },
        Asset {
            path: "sfx/ok.mp3",
            kind: AssetKind::Audio,
            bytes: 1024,
        },
    ];

    let check_case = |action_body: &str| {
        let main = format!(
            r#"use sfx, art from "media"
use play_audio, stop_audio from "nux/audio"

event client opened()

component App
  state name = "ok"
  resource click = sfx()
  resource hero = art()

  on opened
    go

  action go
{action_body}
"#
        );
        let files = [("main.pr", main.as_str()), ("media.pr", media_pr)];
        check_in_with_media(&files, &folder_assets, &[], &[], "main")
    };

    // 1. Bare `Audio` record instead of `.address`.
    let err_bare = check_case("    play_audio(src=click)").expect_err("bare Audio must refuse");
    assert!(
        err_bare.refusals.iter().any(|r| r.message.contains("click.address")),
        "expected click.address hint: {err_bare:?}"
    );

    // 2. Missing folder audio path.
    let err_missing = check_case("    play_audio(src=\"sfx/missing.mp3\")").expect_err("missing audio must refuse");
    assert_eq!(err_missing.refusals[0].id, "asset.missing");

    // 3. Non-audio folder file (.png).
    let err_png = check_case("    play_audio(src=\"assets/hero.png\")").expect_err("png in play_audio must refuse");
    assert_eq!(err_png.refusals[0].id, "asset.kind");

    // 4. Wrong `nuxie/media` kind (`Picture.address` in `play_audio`).
    let err_pic = check_case("    play_audio(src=hero.address)").expect_err("Picture.address in play_audio must refuse");
    assert_eq!(err_pic.refusals[0].id, "asset.kind");
    assert!(err_pic.refusals[0].message.contains("picture"), "{:?}", err_pic.refusals);

    // 5. Unresolvable dynamic template in `play_audio`.
    let err_dyn = check_case("    play_audio(src=`sfx/${name}.mp3`)").expect_err("template in play_audio must refuse");
    assert_eq!(err_dyn.refusals[0].id, "asset.kind");

    // 6. `stop_audio` with typo path is refused; `stop_audio()` and `stop_audio(src=none)` pass.
    let err_stop_typo = check_case("    stop_audio(src=\"sfx/nope.mp3\")").expect_err("stop_audio typo must refuse");
    assert_eq!(err_stop_typo.refusals[0].id, "asset.missing");
    check_case("    stop_audio()\n    stop_audio(src=none)\n    stop_audio(src=\"sfx/ok.mp3\")")
        .expect("stop_audio() / none / valid folder audio must compile");

    // 7. `refresh` on publish-time `audio(...)` resource is refused (`media.asset_fixed`).
    let err_refresh = check_case("    refresh click").expect_err("refresh on audio resource must refuse");
    assert_eq!(err_refresh.refusals[0].id, "media.asset_fixed");
}

#[test]
fn audio_passed_into_visual_sinks_is_refused_as_asset_kind() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

source sfx(): Audio  needs server
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt="crisp click")
  clip
"#;
    let assets = [Asset {
        path: "sfx/hit.wav",
        kind: AssetKind::Audio,
        bytes: 1024,
    }];
    for (label, view_line) in [
        ("image Audio.address", "      image click.address width=100 height=100"),
        ("image bare Audio", "      image click width=100 height=100"),
        ("image quoted audio", "      image \"sfx/hit.wav\" width=100 height=100"),
        ("video Audio.address", "      video click.address width=100 height=100"),
        ("video bare Audio", "      video click width=100 height=100"),
        ("video quoted audio", "      video \"sfx/hit.wav\" width=100 height=100"),
        ("video poster Audio.address", "      video \"\" poster=click.address width=100 height=100"),
        ("video poster bare Audio", "      video \"\" poster=click width=100 height=100"),
        ("model3d Audio.address", "      model3d click.address width=100 height=100"),
        ("model3d bare Audio", "      model3d click width=100 height=100"),
        ("model3d quoted audio", "      model3d \"sfx/hit.wav\" width=100 height=100"),
    ] {
        let main = format!(
            r#"use sfx from "media"
use Audio from "nuxie/media"
use model3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource click = sfx()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Screen(click=click)

component Screen
  props
    click: Audio

  view
    column
{view_line}
"#
        );
        let files = [("main.pr", main.as_str()), ("media.pr", media_pr)];
        let err = check_in_with_media(&files, &assets, &[], &[], "main")
            .err()
            .unwrap_or_else(|| panic!("{label} must be refused"));
        assert_eq!(
            err.refusals[0].id, "asset.kind",
            "{label} should refuse with asset.kind, got {:?}",
            err.refusals
        );
    }

    // Mixed runtime visual expression (`derive url = remote == "" ? clip : remote`) must also refuse.
    let mixed_main = r#"use sfx from "media"

routes nav
  home "/"

event client opened()

component App
  resource click = sfx()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Screen(clip=click.address)

component Screen
  props
    clip: string
  state remote = ""
  derive url = remote == "" ? clip : remote

  view
    image url width=100 height=100
"#;
    let mixed_files = [("main.pr", mixed_main), ("media.pr", media_pr)];
    let mixed_err = check_in_with_media(&mixed_files, &assets, &[], &[], "main")
        .expect_err("mixed runtime image with Audio.address branch must refuse");
    assert_eq!(mixed_err.refusals[0].id, "asset.kind");

    // Statically dead audio branch (`false ? "sfx/hit.wav" : remote`) must NOT false-positive.
    let dead_branch_main = r#"routes nav
  home "/"

event client opened()

component App
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Screen()

component Screen
  state remote = ""
  derive url = false ? "sfx/hit.wav" : remote
  view
    image url width=100 height=100
"#;
    let dead_files = [("main.pr", dead_branch_main)];
    check_in_with_media(&dead_files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("dead audio branch should compile: {}", r.text(&dead_files)));
}

#[test]
fn two_audio_steps_sharing_same_resolved_blob_both_stay_marked_used() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

source sfx(prompt: string): Audio  needs server
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt=prompt)
  clip
"#;
    let main_pr = r#"use sfx from "media"
use play_audio from "nux/audio"

event client opened()

component App
  state alt = false
  resource foo = sfx(prompt="soft click a")
  resource bar = sfx(prompt="soft click b")

  on opened
    go

  action go
    play_audio(src=alt ? foo.address : bar.address)
"#;
    let files = [("main.pr", main_pr), ("media.pr", media_pr)];
    let discovered = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_eq!(discovered.media_steps.len(), 2);
    let shared_hash = "3333333333333333333333333333333333333333333333333333333333333333";
    let shared_path = format!(".nuxie/media/{shared_hash}.mp3");
    let shared_chosen = format!("sha256:{shared_hash}");
    let resolved = [
        ResolvedMedia {
            recipe: &discovered.media_steps[0].recipe,
            chosen: &shared_chosen,
            path: &shared_path,
            width: 0,
            height: 0,
            bytes: 1024,
            duration_ms: 500,
            poster: None,
        },
        ResolvedMedia {
            recipe: &discovered.media_steps[1].recipe,
            chosen: &shared_chosen,
            path: &shared_path,
            width: 0,
            height: 0,
            bytes: 1024,
            duration_ms: 500,
            poster: None,
        },
    ];
    let checked = check_in_with_media(&files, &[], &[], &resolved, "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_eq!(
        checked.used_media_steps.len(),
        2,
        "both distinct audio steps sharing one content-addressed blob must be marked used: {:?}",
        checked.used_media_steps
    );
    let host = emit_for_host(&checked, &files, &HEADER).unwrap();
    let audio_count = host
        .scene
        .assets
        .iter()
        .filter(|a| matches!(a, primer_plan::SceneAsset::Audio { path } if path == &shared_path))
        .count();
    assert_eq!(audio_count, 1, "shared audio blob must be deduplicated in scene.assets");
}

#[test]
fn unreachable_play_audio_action_does_not_mark_media_used_or_bundle_assets() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

source sfx(prompt: string): Audio  needs server
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt=prompt)
  clip
"#;
    let main_pr = r#"use sfx from "media"
use play_audio from "nux/audio"

event client opened()

component App
  resource used_sfx = sfx(prompt="active tap")
  resource dead_sfx = sfx(prompt="unused chime")

  on opened
    play_used

  action play_used
    play_audio(src=used_sfx.address)

  action never_called
    play_audio(src=dead_sfx.address)
    play_audio(src="sfx/dead.mp3")
"#;
    let assets = [Asset {
        path: "sfx/dead.mp3",
        kind: AssetKind::Audio,
        bytes: 1024,
    }];
    let files = [("main.pr", main_pr), ("media.pr", media_pr)];
    let checked = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let used_idx = checked
        .media_steps
        .iter()
        .position(|s| s.key == "used_sfx/clip")
        .unwrap();
    let dead_idx = checked
        .media_steps
        .iter()
        .position(|s| s.key == "dead_sfx/clip")
        .unwrap();
    assert!(checked.used_media_steps.contains(&used_idx));
    assert!(
        !checked.used_media_steps.contains(&dead_idx),
        "audio only referenced in unreachable action must remain unused: {:?}",
        checked.used_media_steps
    );
    let host = emit_for_host(&checked, &files, &HEADER).unwrap();
    assert!(
        host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Audio { path } if path == "media/used_sfx/clip.mp3")),
        "expected used_sfx in scene.assets: {:?}",
        host.scene.assets
    );
    assert!(
        !host
            .scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Audio { path } if path == "media/dead_sfx/clip.mp3" || path == "sfx/dead.mp3")),
        "unreachable action audio must not be bundled into scene.assets: {:?}",
        host.scene.assets
    );
}

#[test]
fn widened_enum_match_in_publish_time_picture_prompt_expands_all_cases() {
    let source = r#"use picture, Picture from "nuxie/media"

component App
  state mode: enum<"a", "b"> = "a"
  state first: enum<"one", "two"> = "one"
  state second: enum<"two", "three"> = "three"
  derive picked =
    match mode
      case "a" => first
      case "b" => second
  derive prompt_text =
    match picked
      case "one" => "sunrise over mountains"
      case "two" => "misty forest trail"
      case "three" => "starlit desert dunes"
  resource hero = picture(model="xai/grok-imagine-image-2.0", prompt=prompt_text)
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("widened enum match in picture prompt failed:\n{}", r.text(&files)));
    let prompts: std::collections::BTreeSet<String> = checked
        .media_steps
        .iter()
        .filter_map(|step| step.prompt.clone())
        .collect();
    assert_eq!(
        prompts,
        std::collections::BTreeSet::from([
            "sunrise over mountains".to_string(),
            "misty forest trail".to_string(),
            "starlit desert dunes".to_string(),
        ]),
        "expected all three widened enum match prompts to expand, got {prompts:?}"
    );
}

#[test]
fn prop_and_shape_shorthand_and_defaults_propagate_into_publish_time_media() {
    let source = r#"use picture, Picture from "nuxie/media"

shape StyleSpec
  mood: enum<"calm", "bold"> = "calm"
  suffix: string = "poster"

routes nav
  home "/"

component App
  state mood: enum<"calm", "bold"> = "bold"
  derive spec = StyleSpec(mood)
  derive default_spec = StyleSpec()
  resource art_a = picture(model="xai/grok-imagine-image-2.0", prompt=`${spec.mood} ${spec.suffix}`)
  resource art_b = picture(model="xai/grok-imagine-image-2.0", prompt=`${default_spec.mood} ${default_spec.suffix}`)

  view
    for e in stack(nav) key=e.id
      Gallery(art_a, art_b)

component Gallery
  props
    art_a: Picture
    art_b: Picture
    fallback_img: string = "assets/fallback.png"

  view
    column
      image art_a.address width=120 height=120
      image art_b.address width=120 height=120
      image fallback_img width=120 height=120
"#;
    let files = [("main.pr", source)];
    let assets = [Asset {
        path: "assets/fallback.png",
        kind: AssetKind::Picture { width: 120, height: 120 },
        bytes: 1024,
    }];
    let checked = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("Wave 2 media test failed:\n{}", r.text(&files)));
    let prompts: std::collections::BTreeSet<String> = checked
        .media_steps
        .iter()
        .filter_map(|step| step.prompt.clone())
        .collect();
    assert!(
        prompts.contains("calm poster") && prompts.contains("bold poster"),
        "expected both calm poster and bold poster, got {prompts:?}"
    );
    let host = emit_for_host(&checked, &files, &HEADER).expect("emit host");
    assert!(
        host.scene
            .assets
            .iter()
            .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/fallback.png")),
        "default folder image prop must be bundled into scene.assets: {:?}",
        host.scene.assets
    );
}

#[test]
fn computed_prop_default_and_imported_shape_default_retain_folder_assets() {
    let photo_pr = r#"fn private_fallback(): string = "assets/hero.png"

export shape Photo
  url: string = private_fallback()
"#;
    let main_pr = r#"use Photo from "photo"

fn local_fallback(): string = "assets/banner.png"

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home(photo=Photo())

component Home
  props
    photo: Photo
    banner: string = local_fallback()

  view
    column
      image photo.url width=100 height=100
      image banner width=100 height=100
      Mini(src=Photo().url)

component Mini
  props
    src: string
  view
    image src width=40 height=40
"#;
    let files = [("main.pr", main_pr), ("photo.pr", photo_pr)];
    let assets = [
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 100, height: 100 }, bytes: 1024 },
        Asset { path: "assets/banner.png", kind: AssetKind::Picture { width: 100, height: 100 }, bytes: 1024 },
    ];
    let checked = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("computed/imported default media failed:\n{}", r.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER).expect("emit host");
    for expected in ["assets/hero.png", "assets/banner.png"] {
        assert!(
            host.scene
                .assets
                .iter()
                .any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == expected)),
            "expected {expected} to be bundled in scene.assets: {:?}",
            host.scene.assets
        );
    }

    // Evaluated defaults (including `??` and template helpers) must bundle the
    // computed winner asset rather than only falling back to dead literal arms,
    // even when a sibling field on the same shape uses an expression unsupported
    // by the media evaluator (e.g. `length([1, 2])`).
    let eval_main = r#"fn opt(): option<string> = some("assets/hero.png")
fn templ_opt(): option<string> = some(`assets/${"badge"}.png`)

shape MediaCard
  cover: string = opt() ?? "assets/other.png"
  icon: string = templ_opt() ?? "assets/other.png"
  count: number = length([1, 2])
  label: string = "hi"

routes nav
  home "/"

component App
  state runtime_label = "live"
  view
    for e in stack(nav) key=e.id
      Screen(card=MediaCard(label=runtime_label))

component Screen
  props
    card: MediaCard
    default_card: MediaCard = MediaCard()
    default_cards: MediaCard[] = [MediaCard()]
    direct_icon: string = MediaCard().icon
    banner: string = opt() ?? "assets/other.png"
  view
    column
      image card.cover width=100 height=100
      image default_card.icon width=40 height=40
      image direct_icon width=40 height=40
      image banner width=100 height=100
      for row in default_cards key=row.label
        image row.icon width=40 height=40
"#;
    let eval_files = [("main.pr", eval_main)];
    let eval_assets = [
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 100, height: 100 }, bytes: 1024 },
        Asset { path: "assets/badge.png", kind: AssetKind::Picture { width: 40, height: 40 }, bytes: 512 },
        Asset { path: "assets/other.png", kind: AssetKind::Picture { width: 100, height: 100 }, bytes: 1024 },
    ];
    let eval_checked = check_in_with_media(&eval_files, &eval_assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("evaluated default media failed:\n{}", r.text(&eval_files)));
    let eval_host = emit_for_host(&eval_checked, &eval_files, &HEADER).expect("emit eval host");
    let bundled: std::collections::BTreeSet<&str> = eval_host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(bundled.contains("assets/hero.png"), "hero.png missing: {bundled:?}");
    assert!(bundled.contains("assets/badge.png"), "badge.png missing: {bundled:?}");
    assert!(!bundled.contains("assets/other.png"), "dead fallback other.png should not be bundled: {bundled:?}");
}

#[test]
fn typed_match_option_lifting_expands_publish_time_media() {
    let source = r#"use picture, Picture from "nuxie/media"

fn selected(mode: enum<"a", "b">): option<string> = match mode { case "a" => "pro", case "b" => none }

component App
  state mode: enum<"a", "b"> = "a"
  resource hero = picture(
    model="xai/grok-imagine-image-2.0",
    prompt=selected(mode) == some("pro") ? "sunset beach" : "snowy peaks"
  )
"#;
    let files = [("main.pr", source)];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("typed match option lifting media failed:\n{}", r.text(&files)));
    let prompts: std::collections::BTreeSet<String> = checked
        .media_steps
        .iter()
        .filter_map(|step| step.prompt.clone())
        .collect();
    assert_eq!(
        prompts,
        std::collections::BTreeSet::from(["sunset beach".to_string(), "snowy peaks".to_string()]),
        "expected both match option-lifted media prompts to expand, got {prompts:?}"
    );
}
