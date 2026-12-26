//! Checking and refusal tests for `video` elements and their attributes.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

use primer_compile::{Asset, AssetKind};
use support::refusals::*;

/// `video` plays an MP4, MOV or WebM file of the folder, with optional
/// `poster=`, `autoplay=`, `muted=`, `loop=`, `fit=` and `label=`, and
/// refuses invalid sources, flags, children, foreign HTML attributes and
/// `paused=`.
#[test]
fn video_tag_and_attributes() {
    let assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 2048 },
        Asset { path: "assets/huge.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: (32 << 20) + 1 },
        Asset { path: "assets/intro.jpg", kind: AssetKind::Picture { width: 1280, height: 720 }, bytes: 4096 },
        Asset { path: "assets/intro.mov", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 32_768 },
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
        Asset { path: "assets/intro.webm", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 32_768 },
        Asset { path: "notes.txt", kind: AssetKind::Other, bytes: 12 },
    ];
    let check_with = |view: &str| {
        let source = with_view(view);
        primer_compile::check_in(&[("main.pr", source.as_str())], &assets, &[], "main")
    };
    let clean_video = |view: &str| {
        if let Err(refused) = check_with(view) {
            panic!("expected clean:\n{}", refused.text(&[("main.pr", &with_view(view))]));
        }
    };
    let refused_video = |view: &str, id: &str| {
        let source = with_view(view);
        let refused = primer_compile::check_in(&[("main.pr", source.as_str())], &assets, &[], "main").expect_err("expected refusal");
        assert!(refused.faults.is_empty(), "{:?}", refused.faults);
        let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
        assert_eq!(ids, [id], "{}", refused.text(&[("main.pr", &source)]));
    };

    // Valid forms: bare video, all flags, poster, fit, label, mov/webm, styles.
    clean_video("column\n  video \"assets/intro.mp4\" width=320 height=180");
    clean_video("column\n  video \"assets/intro.mp4\" poster=\"assets/intro.jpg\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180 border-radius=16 opacity=0.9 label=\"Intro clip\"");
    clean_video("column\n  video \"assets/intro.mov\" autoplay=false muted=false loop=false fit=\"contain\"");
    clean_video("column\n  video \"assets/intro.webm\" fit=\"fill\"");
    // Reactive playback control (`paused=`, `muted=`, `loop=`), `volume=`, `audio=`, `playback-rate=`, `current-time=`, `press=`.
    clean_video("column\n  video \"assets/intro.mp4\" paused=expanded muted=expanded loop=expanded volume=0.75 audio=\"ambient\" playback-rate=1.5 current-time=2.5 press=expand width=320 height=180");
    clean_video("column\n  video \"assets/intro.mp4\" paused=true audio=\"duck\" volume=0 playback-rate=0.25 current-time=0");
    clean_video("column\n  video \"assets/intro.mp4\" paused=false audio=\"exclusive\" volume=1 playback-rate=4.0");

    // Source refusals (non-string, missing, template).
    refused_video("column\n  video width=320", "video.source");
    refused_video("column\n  video expanded width=320", "video.source");
    refused_video("column\n  video `assets/${expanded}.mp4` width=320", "video.source");

    // Missing / wrong asset kind / too large.
    refused_video("column\n  video \"assets/missing.mp4\"", "asset.missing");
    refused_video("column\n  video \"assets/intro.mp4\" poster=\"assets/missing.jpg\"", "asset.missing");
    refused_video("column\n  video \"assets/intro.jpg\"", "asset.kind");
    refused_video("column\n  video \"assets/brand.ttf\"", "asset.kind");
    refused_video("column\n  video \"notes.txt\"", "asset.kind");
    refused_video("column\n  video \"assets/intro.mp4\" poster=\"assets/intro.mp4\"", "asset.kind");
    refused_video("column\n  image \"assets/intro.mp4\" width=320", "asset.kind");
    refused_video("column\n  video \"assets/huge.mp4\"", "asset.too_large");

    // Children refused.
    refused_video("column\n  video \"assets/intro.mp4\"\n    text \"Over\"", "video.children");

    // Poster non-string / template refused.
    refused_video("column\n  video \"assets/intro.mp4\" poster=expanded", "video.poster");
    refused_video("column\n  video \"assets/intro.mp4\" poster=`assets/${expanded}.jpg`", "video.poster");

    // `autoplay=` must be literal true or false; cannot combine `autoplay=` and `paused=`.
    refused_video("column\n  video \"assets/intro.mp4\" autoplay=yes", "video.flag");
    refused_video("column\n  video \"assets/intro.mp4\" autoplay=\"true\"", "video.flag");
    refused_video("column\n  video \"assets/intro.mp4\" autoplay=expanded", "video.flag");
    refused_video("column\n  video \"assets/intro.mp4\" autoplay=true paused=true", "video.autoplay_paused");
    refused_video("column\n  video \"assets/intro.mp4\" autoplay=false paused=expanded", "video.autoplay_paused");

    // Reactive boolean / numeric type and literal range refusals.
    refused_video("column\n  video \"assets/intro.mp4\" loop=1", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" muted=\"true\"", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" paused=1", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" volume=-0.1", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" volume=1.1", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" playback-rate=0.2", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" playback-rate=4.5", "video.value");
    refused_video("column\n  video \"assets/intro.mp4\" current-time=-1", "video.value");

    // `audio=` fixed enum refusal.
    refused_video("column\n  video \"assets/intro.mp4\" audio=\"loud\"", "video.audio");
    refused_video("column\n  video \"assets/intro.mp4\" audio=expanded", "video.audio");

    // Explicitly OUT-of-Nux video attributes refuse with guidance.
    refused_video("column\n  video \"assets/intro.mp4\" loop-start=1", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" loop-end=5", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" while-loading=\"blank\"", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" loading-timeout=3", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" on-frame-return=\"restart\"", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" captions=\"assets/sub.vtt\"", "view.unknown_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" crop=\"center\"", "view.unknown_attribute");

    // Video attributes on non-video tags are refused.
    refused_video("column\n  box autoplay=true", "view.unknown_attribute");
    refused_video("column\n  box paused=true", "view.unknown_attribute");
    refused_video("column\n  box volume=0.5", "view.unknown_attribute");
    refused_video("column\n  box audio=\"duck\"", "view.unknown_attribute");
    refused_video("column\n  box playback-rate=1.5", "view.unknown_attribute");
    refused_video("column\n  box current-time=1", "view.unknown_attribute");
    refused_video("column\n  image \"assets/intro.jpg\" poster=\"assets/intro.jpg\"", "view.unknown_attribute");
    // `ended=` on non-video stays refused via `animationend.spelling`; other video events via `view.event`.
    refused_video("column\n  box ended=toggle", "animationend.spelling");
    refused_video("column\n  box pause=toggle", "view.event");
    refused_video("column\n  box playing=toggle", "view.event");
    refused_video("column\n  box timeupdate=toggle", "view.event");
    refused_video("column\n  box durationchange=toggle", "view.event");
    // `text=` on video is refused once.
    refused_video("column\n  video text=\"assets/intro.mp4\"", "view.unknown_attribute");

    // Foreign HTML video forms refuse cleanly (and `src=` does not double-refuse).
    refused_video("column\n  video src=\"assets/intro.mp4\"", "foreign.src_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" playsinline=true", "foreign.playsinline_attribute");
    refused_video("column\n  video \"assets/intro.mp4\" controls=true", "foreign.controls_attribute");
    refused_video("column\n  Video \"assets/intro.mp4\"", "foreign.capital_video");
}

/// Video events (`ended=`, `pause=`, `playing=`, `timeupdate(t: number)`,
/// `durationchange(d: number)`) and generated media 4-form parity for both
/// `video <source>` and `poster=<expr>` (UNIV-8051).
#[test]
fn video_events_and_generated_media_four_forms() {
    let assets = [
        Asset { path: "assets/intro.jpg", kind: AssetKind::Picture { width: 1280, height: 720 }, bytes: 4096 },
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
        Asset { path: "assets/alt.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
        Asset { path: "assets/alt.jpg", kind: AssetKind::Picture { width: 1280, height: 720 }, bytes: 4096 },
    ];
    let header = primer_compile::Header { app: "app", experience: "video-media", version: 1 };

    // Full 4-form video + poster + events + reactive props compile cleanly.
    let source = r#"
use picture, video, Picture, Video from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource still: Picture = picture(model="test/img", prompt="calm dawn")
  resource intro: Video = video(model="test/vid", prompt="calm waves")
  resource alt: Video = video(model="test/vid", prompt="stormy waves")
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(intro=intro, alt=alt, still=still)

component Home
  props
    intro: Video
    alt: Video
    still: Picture
  state is_paused: boolean = false
  state pick_alt: boolean = false
  state dyn_clip: string = ""
  state dyn_poster: string = ""
  state pos: number = 0
  state dur: number = 0
  state rate: number = 1.25
  state vol: number = 0.5
  state seek_to: number = 0

  action on_done
    is_paused = true
  action on_pause
    is_paused = true
  action on_play
    is_paused = false
  action on_time(t: number)
    pos = t
  action on_dur(d: number)
    dur = d

  view
    column
      // Form 1: quoted folder paths
      video "assets/intro.mp4" poster="assets/intro.jpg" paused=is_paused volume=vol playback-rate=rate current-time=seek_to ended=on_done pause=on_pause playing=on_play timeupdate=on_time durationchange=on_dur width=320 height=180
      // Form 2: single publish-time generated address (poster omitted stays independent)
      video intro.address width=320 height=180
      video intro.address poster=intro.poster width=320 height=180
      video intro.address poster=still.address width=320 height=180
      // Form 3: publish-time finite-domain multi-choice
      video (pick_alt ? alt.address : intro.address) poster=(pick_alt ? alt.poster : intro.poster) width=320 height=180
      // Form 4: runtime string expressions
      video dyn_clip poster=dyn_poster width=320 height=180
"#;
    let (_plan, _names, scene) = primer_compile::compile_with_scene_in(&[("main.pr", source)], &assets, &[], "main", &header)
        .unwrap_or_else(|r| panic!("expected clean compile:\n{}", r.text(&[("main.pr", source)])));
    assert!(scene.assets.iter().any(|a| matches!(a, primer_plan::SceneAsset::Video { path, .. } if path == "media/intro.mp4")));
    assert!(scene.assets.iter().any(|a| matches!(a, primer_plan::SceneAsset::Video { path, .. } if path == "media/alt.mp4")));
    assert!(scene.assets.iter().any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "media/intro.poster.jpg")));
    assert!(scene.assets.iter().any(|a| matches!(a, primer_plan::SceneAsset::Picture { path, .. } if path == "media/still")));

    // Direct-record refusals: `video intro`, `poster=intro`, `poster=still`.
    for (line, expected_id, must_contain) in [
        ("      video intro width=320 height=180", "video.source", "video intro.address"),
        ("      video \"assets/intro.mp4\" poster=intro width=320 height=180", "video.poster", "poster=intro.poster"),
        ("      video \"assets/intro.mp4\" poster=still width=320 height=180", "video.poster", "poster=still.address"),
        ("      video \"assets/intro.mp4\" timeupdate=on_done width=320 height=180", "event.action", "timeupdate"),
        ("      video \"assets/intro.mp4\" durationchange=on_done width=320 height=180", "event.action", "durationchange"),
    ] {
        let bad = format!(r#"
use picture, video, Picture, Video from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource still: Picture = picture(model="test/img", prompt="calm dawn")
  resource intro: Video = video(model="test/vid", prompt="calm waves")
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(intro=intro, still=still)

component Home
  props
    intro: Video
    still: Picture
  state done: boolean = false
  action on_done
    done = true
  view
    column
{line}
"#);
        let err = primer_compile::check_in(&[("main.pr", &bad)], &assets, &[], "main").expect_err("expected refusal");
        assert_eq!(err.refusals[0].id, expected_id, "{}", err.text(&[("main.pr", &bad)]));
        assert!(err.refusals[0].message.contains(must_contain), "{}", err.text(&[("main.pr", &bad)]));
    }
}

/// Regression test for UNIV-8367 P2 #4: `collect_runtime_video_folder_assets`
/// must walk props, `derive`, `fact`, records/fields, helper functions, and
/// nested `if`/`match` action steps with full parity with `image`, bundling
/// every reachable folder `.mp4` and enforcing `asset.too_large`.
#[test]
fn runtime_video_folder_assets_flow_through_props_derive_fact_records_fns_and_if_steps() {
    let source = r#"
routes nav
  home "/"

event client started()

shape Bundle
  clip: string
  other: string

derive global_clip = "assets/from-fact.mp4"

fn pick_video(primary: string, fallback: string, use_primary: boolean): string = use_primary ? primary : fallback

component App
  state pick_alt: boolean = false
  state dynamic_url: string = ""
  derive derived_clip = pick_alt ? "assets/from-derive.mp4" : dynamic_url
  derive bundle = Bundle(clip="assets/from-record.mp4", other="assets/unused-other.mp4")

  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Player(from_prop=derived_clip, rec=bundle, flag=pick_alt)

component Player
  props
    from_prop: string
    rec: Bundle
    flag: boolean

  state chosen: string = ""
  state step_flag: boolean = false

  action choose
    if step_flag
      chosen = "assets/from-if-step.mp4"
    else
      chosen = pick_video(primary=rec.clip, fallback=global_clip, use_primary=flag)

  view
    column
      video (flag ? from_prop : chosen) width=320 height=180
      button id="go" press=choose
        text "Go"
"#;
    let assets = [
        Asset { path: "assets/from-fact.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-derive.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-record.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-if-step.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/unused-other.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
    ];
    let header = primer_compile::Header { app: "app", experience: "video-flow", version: 1 };
    let (_plan, _names, scene) = primer_compile::compile_with_scene_in(&[("main.pr", source)], &assets, &[], "main", &header)
        .unwrap_or_else(|r| panic!("expected clean compile:\n{}", r.text(&[("main.pr", source)])));
    let bundled_videos: Vec<&str> = scene
        .assets
        .iter()
        .filter_map(|a| match a {
            primer_plan::SceneAsset::Video { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    for expected in [
        "assets/from-fact.mp4",
        "assets/from-derive.mp4",
        "assets/from-record.mp4",
        "assets/from-if-step.mp4",
    ] {
        assert!(
            bundled_videos.contains(&expected),
            "expected `{expected}` bundled in scene.assets, got {bundled_videos:?}"
        );
    }
    assert!(
        !bundled_videos.contains(&"assets/unused-other.mp4"),
        "unrelated record field `other` must not be pulled in: {bundled_videos:?}"
    );

    // Oversized folder video flowing through nested `if` step must trigger `asset.too_large`.
    let oversized_assets = [
        Asset { path: "assets/from-fact.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-derive.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-record.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
        Asset { path: "assets/from-if-step.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: (32 << 20) + 1 },
        Asset { path: "assets/unused-other.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
    ];
    let err = primer_compile::check_in(&[("main.pr", source)], &oversized_assets, &[], "main")
        .expect_err("oversized video in if-branch assignment must be refused");
    assert_eq!(err.refusals[0].id, "asset.too_large", "{}", err.text(&[("main.pr", source)]));
}

/// Regression test for UNIV-8367 P2 #6: a runtime `image <string>` must not
/// charge resolved `MediaKind::Video` steps against `check_picture_limits`.
#[test]
fn runtime_image_skips_resolved_generated_video_steps_in_picture_limits() {
    let source = r#"
use video, Video from "nuxie/media"

routes nav
  home "/"

event client started()

component App
  resource intro: Video = video(model="test/vid", prompt="wide 8k clip")
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(intro=intro)

component Home
  props
    intro: Video
  state dyn_img: string = ""
  view
    column
      video intro.address width=320 height=180
      image dyn_img width=100 height=100
"#;
    let checked = primer_compile::check_in(&[("main.pr", source)], &[], &[], "main")
        .unwrap_or_else(|r| panic!("initial stand-in check failed:\n{}", r.text(&[("main.pr", source)])));
    let step = checked.media_steps.iter().find(|s| s.kind == primer_compile::MediaKind::Video).expect("video step");
    let chosen = format!("sha256:{}", "b".repeat(64));
    // Video step whose dimensions exceed `MAX_PICTURE_SIDE` (4096) — valid for a video
    // under `check_video_limits`, but `check_picture_limits` would falsely refuse it!
    let resolved = [primer_compile::ResolvedMedia {
        recipe: &step.recipe,
        chosen: &chosen,
        path: "media/intro.mp4",
        width: 7680,
        height: 4320,
        bytes: 1_000_000,
        duration_ms: 0,
        poster: None,
    }];
    primer_compile::check_in_with_media(&[("main.pr", source)], &[], &[], &resolved, "main")
        .unwrap_or_else(|r| panic!("runtime image must not charge video MediaStep against picture limits:\n{}", r.text(&[("main.pr", source)])));
}

/// An explicit empty placeholder `video ""` compiles cleanly with no folder
/// assets, preserves video attributes, emits a valid scene without referencing
/// missing assets, and maps its `"file"` look entry; bare `video` and empty
/// `poster=""` remain refused.
#[test]
fn empty_placeholder_video_compiles_emits_scene_and_keeps_poster_refused() {
    let source = with_view("column\n  video \"\" width=260 height=160 autoplay=true muted=true loop=true fit=\"cover\"");
    let checked = primer_compile::check_in(&[("main.pr", &source)], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("expected `video \"\"` to check cleanly:\n{}", refused.text(&[("main.pr", &source)])));
    let home = checked.components.iter().find(|c| c.name.text == "Home").expect("Home");
    let Some(primer_compile::checked::ViewNode::Element(column)) = home.view.first() else { panic!("column") };
    let Some(primer_compile::checked::ViewNode::Element(video)) = column.children.first() else { panic!("video") };
    let checked_video = video.video.as_ref().expect("video element keeps Video metadata");
    assert_eq!(checked_video.source, primer_compile::checked::VideoSource::Empty);

    let host = primer_compile::emit_for_host(&checked, &[("main.pr", &source)], &primer_compile::Header { app: "app", experience: "placeholder", version: 1 })
        .expect("emit_for_host should succeed for `video \"\"`");
    assert!(host.scene.assets.is_empty(), "placeholder video must not emit missing assets: {:?}", host.scene.assets);
    assert!(!host.plan.tables().elements.is_empty(), "placeholder video must emit element descriptions");
    assert!(!host.plan.tables().element_objects.is_empty(), "placeholder video must emit element objects");
    let map_home = host.map.components.iter().find(|c| c.name == "Home").expect("Home in map");
    let map_video = map_home.elements.iter().find(|e| e.tag == "video").expect("video in map");
    assert!(
        map_video.looks.iter().any(|look| look.property == "file"),
        "expected `\"file\"` look entry on placeholder `video \"\"`: {:?}",
        map_video.looks
    );

    // Bare `video` without quotes remains refused (`video.source`).
    let bare = with_view("column\n  video width=320");
    let bare_err = primer_compile::check_in(&[("main.pr", &bare)], &[], &[], "main").expect_err("bare video must be refused");
    assert_eq!(bare_err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["video.source"]);

    // Empty `poster=""` remains refused (`asset.missing`).
    let assets = [Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 }];
    let empty_poster = with_view("column\n  video \"assets/intro.mp4\" poster=\"\"");
    let poster_err = primer_compile::check_in(&[("main.pr", &empty_poster)], &assets, &[], "main").expect_err("poster=\"\" must be refused");
    assert_eq!(poster_err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["asset.missing"]);
}
