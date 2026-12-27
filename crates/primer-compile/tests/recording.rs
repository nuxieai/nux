//! Unit and emitter tests for `nux/recording`, its four tags, placement
//! coverage through `emit_for_host`, rest values, `take.unused` warnings, and
//! refusing a broken recording, which stops publish like any other broken
//! line.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{
    Asset, AssetKind, Header, RecordingBoxValue, RecordingCurve, RecordingHeldProgress, RecordingKey, RecordingNumberKey, RecordingParent, RecordingRange, RecordingValue, check_in,
    emit_for_host, read,
};

const HEADER: Header<'static> = Header { app: "app", experience: "recording-test", version: 1 };

const MAIN: &str = "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string)

component Hello
  state chosen = \"\"

  on signed_up
    start

  action start(plan: string)
    chosen = plan
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
";

const WELCOME: &str = "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
";

const TAKE_DEPARTURE: &str = "\
take departure
  event signed_up plan=\"free\"
  expect route welcome
  tap \"close\"
  expect ended
";

const AUDIO_ASSET: Asset<'static> = Asset { path: "assets/vo.wav", kind: AssetKind::Other, bytes: 1024 };

fn compile_host(files: &[(&str, &str)], assets: &[Asset<'_>]) -> primer_compile::ForHost {
    let checked = check_in(files, assets, &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(files)));
    emit_for_host(&checked, files, &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(files)))
}

/// A part of a drawing whose `id` a recording tag also has elsewhere is keyed
/// as the part it is (UNIV-8213): the block's heading for it is read as an
/// element's before the drawing is put together, and the program compiles.
#[test]
fn an_svg_part_sharing_a_recording_tags_id_is_keyed_as_a_part() {
    let welcome = WELCOME.replace(
        "      text \"Ten quiet minutes\" id=\"title\"\n",
        "      text \"Ten quiet minutes\" id=\"title\"\n      svg viewBox=\"0 0 24 24\" width=24 height=24 animation=\"paint\"\n        circle id=\"phone\" cx=12 cy=12 r=4 fill=#000000\n",
    );
    let welcome = format!("keyframes paint\n  \"phone\"\n    0s  fill=#000000\n    1s  fill=#ffffff\n\n{welcome}");
    let recording = format!(
        "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
keyframes launch
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
"
    );
    let files = [("main.pr", MAIN), ("welcome.pr", welcome.as_str()), ("recordings/launch.pr", recording.as_str())];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 1);
}

/// An `svg` whose own `id` a recording tag also has keeps its own paint
/// animation: the heading it plays for itself is read before its keyed paint
/// is listed, so what it draws is byte for byte what it draws when the
/// recording tag has another `id` (UNIV-8213, #9980 round 5).
#[test]
fn an_svg_sharing_a_recording_tags_id_keeps_its_own_paint_animation() {
    let compiled = |device: &str| {
        let welcome = WELCOME.replace(
            "      text \"Ten quiet minutes\" id=\"title\"\n",
            "      text \"Ten quiet minutes\" id=\"title\"\n      svg id=\"phone\" viewBox=\"0 0 24 24\" width=24 height=24 animation=\"paint\"\n        circle cx=12 cy=12 r=4\n",
        );
        let welcome = format!("keyframes paint\n  \"phone\"\n    0s  fill=#000000\n    1s  fill=#ffffff\n\n{welcome}");
        let recording = format!(
            "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
keyframes launch
  \"{device}\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"{device}\" take=departure
"
        );
        let files = [("main.pr", MAIN.to_string()), ("welcome.pr", welcome), ("recordings/launch.pr", recording)];
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        compile_host(&files, &[])
    };
    let (shared, apart) = (compiled("phone"), compiled("device"));
    assert_eq!(shared.scene.file, apart.scene.file, "the svg's drawing and its paint keys are the same whatever the recording tag is called");
}

/// An SVG part whose own `id` a recording tag also has elsewhere keeps its own
/// `d` morphing and paint animations: its own heading is available before
/// `animation_fits` and `part.keyed` are read (UNIV-8213, #9980 round 6).
#[test]
fn an_svg_part_with_own_animation_sharing_a_recording_tags_id_morphs_d_and_paints() {
    let compile_morph = |device: &str| {
        let welcome = WELCOME.replace(
            "      text \"Ten quiet minutes\" id=\"title\"\n",
            "      text \"Ten quiet minutes\" id=\"title\"\n      svg viewBox=\"0 0 24 24\" width=24 height=24\n        path id=\"phone\" d=\"M0 0 L10 0 L10 10 Z\" fill=#000000 animation=\"morph\"\n",
        );
        let welcome = format!(
            "keyframes morph\n  \"phone\"\n    0s  d=\"M0 0 L10 0 L10 10 Z\"\n    1s  d=\"M0 0 L20 0 L20 20 Z\"\n\n{welcome}"
        );
        let recording = format!(
            "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
keyframes launch
  \"{device}\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"{device}\" take=departure
"
        );
        let files = [("main.pr", MAIN.to_string()), ("welcome.pr", welcome), ("recordings/launch.pr", recording)];
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        compile_host(&files, &[])
    };
    let (shared_morph, apart_morph) = (compile_morph("phone"), compile_morph("device"));
    assert_eq!(
        shared_morph.scene.file, apart_morph.scene.file,
        "a path morphing d under its own heading emits identically whatever the recording tag is called"
    );

    let compile_paint = |device: &str| {
        let welcome = WELCOME.replace(
            "      text \"Ten quiet minutes\" id=\"title\"\n",
            "      text \"Ten quiet minutes\" id=\"title\"\n      svg viewBox=\"0 0 24 24\" width=24 height=24\n        path id=\"phone\" d=\"M0 0 L10 0 L10 10 Z\" fill=#000000 animation=\"paint\"\n",
        );
        let welcome = format!(
            "keyframes paint\n  \"phone\"\n    0s  fill=#000000\n    1s  fill=#ffffff\n\n{welcome}"
        );
        let recording = format!(
            "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
keyframes launch
  \"{device}\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"{device}\" take=departure
"
        );
        let files = [("main.pr", MAIN.to_string()), ("welcome.pr", welcome), ("recordings/launch.pr", recording)];
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        compile_host(&files, &[])
    };
    let (shared_paint, apart_paint) = (compile_paint("phone"), compile_paint("device"));
    assert_eq!(
        shared_paint.scene.file, apart_paint.scene.file,
        "a path animating fill under its own heading emits identically whatever the recording tag is called"
    );
}

/// Even when the same `keyframes` block is played in a component with a
/// recording tag of the same `id` (forcing the heading to be deferred), an SVG
/// part or outer `<svg>` binding that block undefer-resolves its own heading
/// before `animation_fits` and `keyed_properties` (UNIV-8213, #9980 round 6).
#[test]
fn a_shared_block_deferred_for_a_recording_tag_undefers_before_part_and_svg_checks() {
    // 1. Valid shared block keying `scale` on both a recording-device and a path part.
    let compile_shared = |device: &str| {
        let welcome = WELCOME.replace(
            "      text \"Ten quiet minutes\" id=\"title\"\n",
            "      text \"Ten quiet minutes\" id=\"title\"\n      svg viewBox=\"0 0 24 24\" width=24 height=24\n        path id=\"phone\" d=\"M0 0 L10 0 L10 10 Z\" fill=#000000 animation=\"shared\"\n",
        );
        let welcome = format!(
            "keyframes shared\n  \"phone\"\n    0s  scale=1\n    1s  scale=0.8\n\n{welcome}"
        );
        let recording = format!(
            "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
component Launch
  view
    column width=360 height=640 animation=\"shared\"
      recording-device id=\"{device}\" take=departure
"
        );
        let files = [("main.pr", MAIN.to_string()), ("welcome.pr", welcome), ("recordings/launch.pr", recording)];
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (*path, text.as_str())).collect();
        compile_host(&files, &[])
    };
    let shared = compile_shared("phone");
    assert_eq!(shared.recordings.len(), 1);

    // 2. Invalid property (`d`) on an outer `<svg>` whose own heading was deferred
    // must be refused by `animation_fits` (`keyframes.d_on_shape`), not silently skipped.
    let welcome = WELCOME.replace(
        "      text \"Ten quiet minutes\" id=\"title\"\n",
        "      text \"Ten quiet minutes\" id=\"title\"\n      svg id=\"phone\" viewBox=\"0 0 24 24\" width=24 height=24 animation=\"bad_svg\"\n        circle cx=12 cy=12 r=4 fill=#000000\n",
    );
    let welcome = format!(
        "keyframes bad_svg\n  \"phone\"\n    0s  d=\"M0 0 L10 0 L10 10 Z\"\n    1s  d=\"M0 0 L20 0 L20 20 Z\"\n\n{welcome}"
    );
    let recording = format!(
        "\
use recording-device from \"nux/recording\"

{TAKE_DEPARTURE}
component Launch
  view
    column width=360 height=640 animation=\"bad_svg\"
      recording-device id=\"phone\" take=departure
"
    );
    let files = [("main.pr", MAIN), ("welcome.pr", welcome.as_str()), ("recordings/launch.pr", recording.as_str())];
    let refused = check_in(&files, &[], &[], "main").expect_err("`d` on outer svg must be refused even when deferred");
    assert!(
        refused.refusals.iter().any(|r| r.id == "keyframes.d_on_shape"),
        "{:#?}",
        refused.refusals
    );
}

#[test]
fn reader_reads_decimal_times_for_tags_and_keyframes() {
    let parsed = read("keyframes launch\n  0s opacity=1\n  3.2s opacity=1\n");
    assert!(parsed.refusals.is_empty(), "{:?}", parsed.refusals);

    let tag_parsed = read("component Launch\n  view\n    column\n      recording-export poster=3.2s\n");
    assert!(tag_parsed.refusals.is_empty(), "{:?}", tag_parsed.refusals);
}

#[test]
fn every_accepted_placement_and_rest_goes_through_emitter() {
    // 1. Recording in main.pr with all four tags directly beneath root and minimal attributes (rests filled in).
    let main_with_rec = format!(
        "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"
{MAIN}
{TAKE_DEPARTURE}
keyframes launch_work  work-start=500ms  work-end=2.5s
  0s opacity=1
  3s opacity=1

component MainLaunch
  view
    column id=\"stage\" width=1920 height=1080 animation=\"launch_work\"
      recording-device id=\"phone\" take=departure
      recording-camera id=\"cam\"
      recording-audio id=\"vo\" file=\"assets/vo.wav\"
      recording-export id=\"exp\"
"
    );

    // 2. Recording in another top-level file, with all four tags beneath a nested column,
    //    take in main.pr (another file), and every optional attribute written.
    let sibling_rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

keyframes sibling_tl
  0s opacity=1
  4.5s opacity=1

component SiblingLaunch
  view
    column id=\"canvas\" width=1080 height=1920 animation=\"sibling_tl\"
      column id=\"nest\"
        recording-device id=\"phone\" take=departure look=\"3d\" shadow=\"soft\" touches=\"dot\" translate-x=12 translate-y=-8 translate-z=4 rotate-x=5 rotate-y=-10 rotate=3 scale=0.9 opacity=0.85 time=1.2s width=390 height=844 top=100 left=40
        recording-camera id=\"cam\" yaw=10 pitch=-5 roll=2 pan-x=4 pan-y=-6 zoom=1.4 focal-length=35 aperture=2.8 focus=120 target=\"title\" target-device=\"phone\" target-framing=0.4 target-strength=0.8
        recording-audio id=\"vo\" file=\"assets/vo.wav\" volume=0.75 muted=true playback-rate=1.25 current-time=400.5ms
        recording-export id=\"exp\" fps=30 poster=1.5s made-with-nuxie=false
";

    // 3. Recording in a subfolder, with its own take in the same file, testing `look="none"`,
    //    `touches="none"`, and `target=none`.
    let subfolder_rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

take subfolder_story
  event signed_up plan=\"pro\"
  expect has \"title\"
  tap \"close\"
  expect ended

keyframes sub_tl
  0ms opacity=1
  2s opacity=1

component SubfolderLaunch
  view
    column width=1280 height=720 animation=\"sub_tl\"
      recording-device id=\"dev\" take=subfolder_story look=\"none\" touches=\"none\" margin=16
      recording-camera target=none target-device=\"dev\"
      recording-audio file=\"assets/vo.wav\"
      recording-export
";

    let files = [
        ("main.pr", main_with_rec.as_str()),
        ("welcome.pr", WELCOME),
        ("launch.pr", sibling_rec),
        ("recordings/story.pr", subfolder_rec),
    ];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    assert!(host.warnings.is_empty(), "unexpected warnings: {:?}", host.warnings);
    assert_eq!(host.recordings.len(), 3);

    // None of the three recording components are in the shipped plan.
    let plan_components: Vec<&str> = host
        .plan
        .tables()
        .components
        .iter()
        .map(|row| host.plan.tables().string(row.name).unwrap_or_default())
        .collect();
    assert_eq!(plan_components, ["Welcome"]);

    // Verify MainLaunch (rest values + work-start poster + root-level placement).
    let main_rec = host.recordings.iter().find(|r| r.component == "MainLaunch").expect("MainLaunch");
    assert_eq!(main_rec.file, "main.pr");
    assert_eq!((main_rec.width, main_rec.height), (1920, 1080));
    assert_eq!(main_rec.keyframes, "launch_work");
    assert_eq!(main_rec.duration_ms, 3000.0);
    assert_eq!(main_rec.work_start_ms, 500.0);
    assert_eq!(main_rec.work_end_ms, 2500.0);
    assert_eq!(main_rec.tags.len(), 4);

    let dev = &main_rec.tags[0];
    assert_eq!(dev.tag, "recording-device");
    assert_eq!(dev.id.as_deref(), Some("phone"));
    assert_eq!(dev.place.parents, [RecordingParent { tag: "column".into(), id: Some("stage".into()) }]);
    assert_eq!(dev.place.child_index, 0);
    assert_eq!(dev.attribute("take"), Some(&RecordingValue::Take("departure".into())));
    assert_eq!(dev.attribute("look"), Some(&RecordingValue::Choice("3d".into())));
    assert_eq!(dev.attribute("shadow"), Some(&RecordingValue::Choice("contact".into())));
    assert_eq!(dev.attribute("touches"), Some(&RecordingValue::Choice("soft".into())));
    assert_eq!(dev.attribute("scale"), Some(&RecordingValue::Number(1.0)));
    assert_eq!(dev.attribute("opacity"), Some(&RecordingValue::Number(1.0)));
    assert_eq!(dev.attribute("time"), Some(&RecordingValue::TimeMs(0.0)));

    let cam = &main_rec.tags[1];
    assert_eq!(cam.tag, "recording-camera");
    assert_eq!(cam.place.child_index, 1);
    assert_eq!(cam.attribute("zoom"), Some(&RecordingValue::Number(1.0)));
    assert_eq!(cam.attribute("focal-length"), Some(&RecordingValue::Number(50.0)));
    assert_eq!(cam.attribute("aperture"), Some(&RecordingValue::Number(0.0)));
    assert_eq!(cam.attribute("focus"), Some(&RecordingValue::Number(0.0)));
    assert_eq!(cam.attribute("target"), Some(&RecordingValue::ElementId(None)));
    assert_eq!(cam.attribute("target-device"), Some(&RecordingValue::Id(None)));
    assert_eq!(cam.attribute("target-framing"), Some(&RecordingValue::Number(0.5)));
    assert_eq!(cam.attribute("target-strength"), Some(&RecordingValue::Number(1.0)));

    let aud = &main_rec.tags[2];
    assert_eq!(aud.tag, "recording-audio");
    assert_eq!(aud.attribute("file"), Some(&RecordingValue::File("assets/vo.wav".into())));
    assert_eq!(aud.attribute("volume"), Some(&RecordingValue::Number(1.0)));
    assert_eq!(aud.attribute("muted"), Some(&RecordingValue::Boolean(false)));
    assert_eq!(aud.attribute("playback-rate"), Some(&RecordingValue::Number(1.0)));
    assert_eq!(aud.attribute("current-time"), Some(&RecordingValue::TimeMs(0.0)));

    let exp = &main_rec.tags[3];
    assert_eq!(exp.tag, "recording-export");
    assert_eq!(exp.attribute("fps"), Some(&RecordingValue::Number(60.0)));
    assert_eq!(exp.attribute("poster"), Some(&RecordingValue::TimeMs(500.0)));
    assert_eq!(exp.attribute("made-with-nuxie"), Some(&RecordingValue::Boolean(true)));

    // Verify SiblingLaunch (nested placement + all optional attributes written + box attributes).
    let sib = host.recordings.iter().find(|r| r.component == "SiblingLaunch").expect("SiblingLaunch");
    assert_eq!(sib.file, "launch.pr");
    assert_eq!((sib.width, sib.height), (1080, 1920));
    assert_eq!(sib.duration_ms, 4500.0);
    let expected_parents = vec![
        RecordingParent { tag: "column".into(), id: Some("canvas".into()) },
        RecordingParent { tag: "column".into(), id: Some("nest".into()) },
    ];
    for (idx, tag) in sib.tags.iter().enumerate() {
        assert_eq!(tag.place.parents, expected_parents, "tag {}", tag.tag);
        assert_eq!(tag.place.child_index, idx, "tag {}", tag.tag);
    }
    let sib_dev = &sib.tags[0];
    assert_eq!(sib_dev.attribute("look"), Some(&RecordingValue::Choice("3d".into())));
    assert_eq!(sib_dev.attribute("shadow"), Some(&RecordingValue::Choice("soft".into())));
    assert_eq!(sib_dev.attribute("touches"), Some(&RecordingValue::Choice("dot".into())));
    assert_eq!(sib_dev.attribute("translate-y"), Some(&RecordingValue::Number(-8.0)));
    assert_eq!(sib_dev.attribute("time"), Some(&RecordingValue::TimeMs(1200.0)));
    assert!(sib_dev.box_attributes.iter().any(|b| b.name == "width" && b.value == RecordingBoxValue::Number(390.0)));
    assert!(sib_dev.box_attributes.iter().any(|b| b.name == "height" && b.value == RecordingBoxValue::Number(844.0)));
    assert!(sib_dev.box_attributes.iter().any(|b| b.name == "top" && b.value == RecordingBoxValue::Number(100.0)));
    assert!(sib_dev.box_attributes.iter().any(|b| b.name == "left" && b.value == RecordingBoxValue::Number(40.0)));

    let sib_cam = &sib.tags[1];
    assert_eq!(sib_cam.attribute("target"), Some(&RecordingValue::ElementId(Some("title".into()))));
    assert_eq!(sib_cam.attribute("target-device"), Some(&RecordingValue::Id(Some("phone".into()))));
    assert_eq!(sib_cam.attribute("focal-length"), Some(&RecordingValue::Number(35.0)));
    assert_eq!(sib_cam.attribute("aperture"), Some(&RecordingValue::Number(2.8)));

    let sib_aud = &sib.tags[2];
    assert_eq!(sib_aud.attribute("volume"), Some(&RecordingValue::Number(0.75)));
    assert_eq!(sib_aud.attribute("muted"), Some(&RecordingValue::Boolean(true)));
    assert_eq!(sib_aud.attribute("playback-rate"), Some(&RecordingValue::Number(1.25)));
    assert_eq!(sib_aud.attribute("current-time"), Some(&RecordingValue::TimeMs(400.5)));

    let sib_exp = &sib.tags[3];
    assert_eq!(sib_exp.attribute("fps"), Some(&RecordingValue::Number(30.0)));
    assert_eq!(sib_exp.attribute("poster"), Some(&RecordingValue::TimeMs(1500.0)));
    assert_eq!(sib_exp.attribute("made-with-nuxie"), Some(&RecordingValue::Boolean(false)));

    // Verify SubfolderLaunch (`look="none"`, `touches="none"`, `target=none`, margin expansion).
    let sub = host.recordings.iter().find(|r| r.component == "SubfolderLaunch").expect("SubfolderLaunch");
    assert_eq!(sub.file, "recordings/story.pr");
    assert_eq!(sub.tags[0].attribute("look"), Some(&RecordingValue::Choice("none".into())));
    assert_eq!(sub.tags[0].attribute("touches"), Some(&RecordingValue::Choice("none".into())));
    assert_eq!(sub.tags[0].box_attributes.len(), 4);
    assert_eq!(sub.tags[1].attribute("target"), Some(&RecordingValue::ElementId(None)));
    assert_eq!(sub.tags[1].attribute("target-device"), Some(&RecordingValue::Id(Some("dev".into()))));
    assert_eq!(sub.tags[3].attribute("poster"), Some(&RecordingValue::TimeMs(0.0)));
}

#[test]
fn recording_component_allows_props_state_action_and_animator() {
    let rec = "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

keyframes idle_pulse
  \"caption\"
    0s opacity=1
    1s opacity=0.9

component RichRecording
  props
    label: string
  state count = 0
  action bump
    count = count + 1
  animator
    layer mood
      entry
        to idle
      state idle  animation=\"idle_pulse\"
  view
    column width=1920 height=1080 animation=\"launch\"
      text label id=\"caption\"
      recording-device id=\"phone\" take=departure
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/rich.pr", rec)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 1);
    assert_eq!(host.recordings[0].component, "RichRecording");
}

#[test]
fn recording_component_allows_on_calling_own_action() {
    let rec = "\
use recording-device from \"nux/recording\"
use signed_up from \"main\"

keyframes launch
  0s opacity=1
  3s opacity=1

component OnBeforeView
  state chosen = \"\"
  on signed_up
    remember
  action remember(plan: string)
    chosen = plan
  view
    column width=1920 height=1080 animation=\"launch\"
      text chosen id=\"caption\"
      recording-device id=\"phone\" take=departure

component OnAfterView
  state started = false
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure
  on signed_up
    begin
  action begin
    started = true
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/on_rec.pr", rec)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 2);
    assert!(host.recordings.iter().any(|r| r.component == "OnBeforeView"));
    assert!(host.recordings.iter().any(|r| r.component == "OnAfterView"));
}

#[test]
fn recording_component_allows_task() {
    let rec = "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component TaskBeforeView
  state ready = false
  state count = 0
  task tick  when ready  key=count
    after(1s, bump)
  task daily  when ready
    after(next 09:00, bump)
  task repeat  when ready
    every(2s, bump)
  task immediate  when ready
    change(bump)
  action bump
    count = count + 1
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure

component TaskAfterView
  state ready = false
  state done = false
  view
    column width=1920 height=1080 animation=\"launch\"
      column
        recording-device id=\"phone\" take=departure
  task settle  when ready
    change(finish)
  action finish
    done = true
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/task_rec.pr", rec)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 2);
    assert!(host.recordings.iter().any(|r| r.component == "TaskBeforeView"));
    assert!(host.recordings.iter().any(|r| r.component == "TaskAfterView"));
}

#[test]
fn recording_placements_with_on_task_and_all_members_emit_clean_and_leave_plan_unchanged() {
    let base_main = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let base_files = [("main.pr", base_main.as_str()), ("welcome.pr", WELCOME)];
    let base_host = compile_host(&base_files, &[]);

    let rec = "\
use recording-device from \"nux/recording\"
use signed_up from \"main\"

event server remote_ping()
resource remote_flag: boolean  needs server

keyframes launch
  0s opacity=1
  3s opacity=1

keyframes idle_pulse
  \"caption\"
    0s opacity=1
    1s opacity=0.9

component OnlyOn
  state noted = false
  on signed_up
    mark
  on remote_ping
    mark
  action mark
    noted = true
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure

component OnlyTask
  state ready = false
  state count = 0
  task poll  when ready and remote_flag
    after(1s, bump)
  action bump
    count = count + 1
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure

component BothOnAndTask
  state armed = false
  on signed_up
    arm
  task fire  when armed
    change(disarm)
  action arm
    armed = true
  action disarm
    armed = false
  view
    column width=1920 height=1080 animation=\"launch\"
      recording-device id=\"phone\" take=departure

component FullRecording
  props
    label: string
  state armed = false
  state count = 0
  on signed_up
    arm
  task tick  when armed  key=count
    after(1s, bump)
  action arm
    armed = true
  action bump
    count = count + 1
  animator
    layer mood
      entry
        to idle
      state idle  animation=\"idle_pulse\"
  view
    column width=1920 height=1080 animation=\"launch\"
      text label id=\"caption\"
      recording-device id=\"phone\" take=departure
";
    let files = [("main.pr", base_main.as_str()), ("welcome.pr", WELCOME), ("recordings/all.pr", rec)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 4);
    assert!(host.warnings.is_empty(), "unexpected warnings: {:?}", host.warnings);
    assert!(host.server.is_none(), "recordings must not require a server program");
    assert_eq!(host.plan.tables().components.len(), base_host.plan.tables().components.len());
    assert_eq!(host.plan.tables().entries.len(), base_host.plan.tables().entries.len());
    assert_eq!(host.plan.tables().tasks.len(), base_host.plan.tables().tasks.len());
    assert_eq!(
        primer_plan::encode_plan(host.plan.tables()).expect("encode with recordings"),
        primer_plan::encode_plan(base_host.plan.tables()).expect("encode base"),
        "shipped plan bytes must be identical"
    );
}

#[test]
fn unplayed_take_produces_warning_naming_device_line_and_still_runs_as_test() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.warnings.warnings.len(), 1);
    let w = &host.warnings.warnings[0];
    assert_eq!(w.id, "take.unused");
    assert!(w.message.contains("departure"), "{}", w.message);
    assert!(w.fix.contains("recording-device id=\"phone\" take=departure"), "{}", w.fix);
    assert!(host.tests.iter().any(|t| t.name == "departure"));
}

#[test]
fn broken_to_compile_and_broken_to_read_recordings_are_refused() {
    let broken_compile = "\
use recording-device, recording-camera from \"nux/recording\"

component BrokenCompile
  view
    column width=1921 height=1080 animation=\"nonexistent 5s\"
      recording-device id=\"phone\" take=missing_take
      recording-camera target=\"no_such_id\" target-device=\"missing_dev\"
";
    let broken_read = "\
use recording-device from \"nux/recording\"

component BrokenRead
  action broken(@@@)
    this is not valid syntax === \"unclosed
  view
    column width=1920 height=1080
      recording-device id=\"phone\" take=departure
";
    // Each broken recording on its own is refused, and the refusal names its file.
    for (path, source) in [("recordings/broken_compile.pr", broken_compile), ("recordings/broken_read.pr", broken_read)] {
        let files = [("main.pr", MAIN), ("welcome.pr", WELCOME), (path, source)];
        let refused = check_in(&files, &[], &[], "main").expect_err(path);
        let file = path.trim_end_matches(".pr");
        assert!(refused.refusals.iter().any(|r| r.file == file), "{path}: {}", refused.text(&files));
    }
}

#[test]
fn every_keyable_attribute_of_every_recording_tag_checks_and_emits() {
    let rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

keyframes all_keys  work-start=200ms  work-end=4.8s
  \"phone\" from=200ms to=4.5s
    0.2s translate-x=-10 translate-y=20 translate-z=-5 rotate-x=4 rotate-y=-18 rotate=6 scale=0.85 opacity=0.5 time=0s animation-timing-function=\"linear\"
    2s translate-x=0 translate-y=0 translate-z=0 rotate-x=0 rotate-y=0 rotate=0 scale=1 opacity=1 time=1.8s animation-timing-function=\"ease-out\"
  \"camera\" from=500ms
    0.5s yaw=-15 pitch=8 roll=-3 pan-x=12 pan-y=-6 zoom=1.3 focal-length=35 aperture=2.8 focus=120 target=none target-framing=0.4 target-strength=0.8 animation-timing-function=\"ease-in-out\"
    2.5s yaw=0 pitch=0 roll=0 pan-x=0 pan-y=0 zoom=1 focal-length=50 aperture=0 focus=0 target=\"title\" target-framing=0.5 target-strength=1 animation-timing-function=\"linear\"
    4s target=none
  \"vo\" to=5s
    0s volume=0 muted=true playback-rate=0.75 current-time=500ms animation-timing-function=\"linear\"
    3s volume=1 muted=false playback-rate=1.25 current-time=3.5s
    5s volume=0

component AllKeys
  view
    column id=\"stage\" width=360 height=640 animation=\"all_keys\"
      recording-device id=\"phone\" take=departure
      recording-camera id=\"camera\"
      recording-audio id=\"vo\" file=\"assets/vo.wav\"
      recording-export id=\"exp\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/all.pr", rec)];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    assert_eq!(host.recordings.len(), 1);
    let r = &host.recordings[0];
    assert_eq!(r.duration_ms, 5000.0);
    assert_eq!(r.work_start_ms, 200.0);
    assert_eq!(r.work_end_ms, 4800.0);

    let phone = r.tags.iter().find(|t| t.id.as_deref() == Some("phone")).unwrap();
    assert_eq!(phone.range, RecordingRange { from_ms: Some(200.0), to_ms: Some(4500.0) });
    let device_attrs: Vec<&str> = phone.tracks.iter().map(|t| t.attribute.as_str()).collect();
    assert_eq!(
        device_attrs,
        ["translate-x", "translate-y", "translate-z", "rotate-x", "rotate-y", "rotate", "scale", "opacity", "time"]
    );
    for track in &phone.tracks {
        assert!(track.held.is_none(), "device track `{}` should ease", track.attribute);
        assert_eq!(track.keys.len(), 2);
    }
    let time_track = phone.track("time").unwrap();
    assert_eq!(time_track.keys[0], RecordingKey { time_ms: 200.0, value: RecordingValue::TimeMs(0.0), curve: RecordingCurve::Linear });
    assert_eq!(time_track.keys[1].value, RecordingValue::TimeMs(1800.0));
    assert_eq!(time_track.keys[1].value.seconds(), Some(1.8));

    let camera = r.tags.iter().find(|t| t.id.as_deref() == Some("camera")).unwrap();
    assert_eq!(camera.range, RecordingRange { from_ms: Some(500.0), to_ms: None });
    let cam_attrs: Vec<&str> = camera.tracks.iter().map(|t| t.attribute.as_str()).collect();
    assert_eq!(
        cam_attrs,
        ["yaw", "pitch", "roll", "pan-x", "pan-y", "zoom", "focal-length", "aperture", "focus", "target", "target-framing", "target-strength"]
    );
    for track in &camera.tracks {
        if track.attribute == "target" {
            assert!(track.held.is_some(), "camera target should carry held progress");
        } else {
            assert!(track.held.is_none(), "camera `{}` should ease", track.attribute);
        }
    }
    let target_track = camera.track("target").unwrap();
    assert_eq!(target_track.keys.len(), 3);
    assert_eq!(target_track.keys[0].value, RecordingValue::ElementId(None));
    assert_eq!(target_track.keys[1].value, RecordingValue::ElementId(Some("title".into())));
    assert_eq!(target_track.keys[2].value, RecordingValue::ElementId(None));

    let vo = r.tags.iter().find(|t| t.id.as_deref() == Some("vo")).unwrap();
    assert_eq!(vo.range, RecordingRange { from_ms: None, to_ms: Some(5000.0) });
    let vo_attrs: Vec<&str> = vo.tracks.iter().map(|t| t.attribute.as_str()).collect();
    assert_eq!(vo_attrs, ["volume", "muted", "playback-rate", "current-time"]);
    assert!(vo.track("volume").unwrap().held.is_none());
    assert!(vo.track("playback-rate").unwrap().held.is_none());
    assert!(vo.track("current-time").unwrap().held.is_none());
    assert!(vo.track("muted").unwrap().held.is_some(), "boolean `muted` should carry held progress");
    let current_time = vo.track("current-time").unwrap();
    assert_eq!(current_time.keys[0].value, RecordingValue::TimeMs(500.0));
    assert_eq!(current_time.keys[1].value, RecordingValue::TimeMs(3500.0));
}

#[test]
fn two_frames_at_one_time_with_two_curves_and_springs_and_mixed_elements() {
    // Follows DESIGN-recordings.md program (2): ordinary `title` element + host tags
    // (`phone`, `camera`, `theme`), two frames at 1.2s with two curves (bounce spring
    // and linear), plus a nested column placement with a 3-number physics spring.
    let rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

keyframes timeline  work-end=10.4s
  \"title\" to=1.6s
    1.2s opacity=1
    1.6s opacity=0
  \"phone\" from=1.2s
    1.2s rotate-y=-18 animation-timing-function=\"-primer-spring(0)\"
    2.4s rotate-y=0
    1.2s time=0s animation-timing-function=\"linear\"
    6s time=4.8s animation-timing-function=\"linear\"
    7s time=4.8s animation-timing-function=\"linear\"
    11s time=8.8s
  \"camera\"
    3.4s target=none animation-timing-function=\"ease-in-out\"
    4.2s target=\"title\"
    7.4s target=\"title\" animation-timing-function=\"ease-in-out\"
    8.2s target=none
  \"theme\" from=1.2s
    9.4s volume=1 animation-timing-function=\"linear\"
    10.4s volume=0

component Launch
  view
    column width=360 height=640 animation=\"timeline\"
      recording-device id=\"phone\" take=departure shadow=\"soft\"
      column id=\"title\"
        text \"Speak before you land.\"
      recording-camera id=\"camera\"
      recording-audio id=\"theme\" file=\"assets/vo.wav\"
      recording-export poster=3.2s

keyframes nested_tl
  \"caption\"
    0s opacity=0
    1s opacity=1
  \"nested_phone\" from=500ms to=3s
    0.5s scale=0.8 animation-timing-function=\"-primer-spring(170, 26, 1)\"
    2s scale=1
    0.5s time=0s animation-timing-function=\"linear\"
    3s time=2.5s
  \"nested_cam\"
    1s zoom=1.2 animation-timing-function=\"-primer-spring(0.4)\"
    2s zoom=1
  \"nested_audio\" from=500ms
    0.5s volume=0.5 animation-timing-function=\"linear\"
    3s volume=0

component NestedLaunch
  view
    column id=\"root_box\" width=1080 height=1920 animation=\"nested_tl\"
      text \"Intro\" id=\"caption\"
      column id=\"nest\"
        recording-device id=\"nested_phone\" take=departure
        recording-camera id=\"nested_cam\"
        recording-audio id=\"nested_audio\" file=\"assets/vo.wav\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", rec)];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    assert_eq!(host.recordings.len(), 2);

    let launch = host.recordings.iter().find(|r| r.component == "Launch").unwrap();
    assert_eq!(launch.duration_ms, 11000.0);
    assert_eq!(launch.work_start_ms, 0.0);
    assert_eq!(launch.work_end_ms, 10400.0);

    let phone = launch.tags.iter().find(|t| t.id.as_deref() == Some("phone")).unwrap();
    assert_eq!(phone.range, RecordingRange { from_ms: Some(1200.0), to_ms: None });
    let rot = phone.track("rotate-y").unwrap();
    assert_eq!(rot.keys.len(), 2);
    assert_eq!(rot.keys[0], RecordingKey { time_ms: 1200.0, value: RecordingValue::Number(-18.0), curve: RecordingCurve::SpringBounce(0.0) });
    assert_eq!(rot.keys[1].time_ms, 2400.0);
    assert_eq!(rot.keys[1].value, RecordingValue::Number(0.0));
    let time = phone.track("time").unwrap();
    assert_eq!(time.keys.len(), 4);
    assert_eq!(time.keys[0], RecordingKey { time_ms: 1200.0, value: RecordingValue::TimeMs(0.0), curve: RecordingCurve::Linear });
    assert_eq!(time.keys[1], RecordingKey { time_ms: 6000.0, value: RecordingValue::TimeMs(4800.0), curve: RecordingCurve::Linear });
    assert_eq!(time.keys[2], RecordingKey { time_ms: 7000.0, value: RecordingValue::TimeMs(4800.0), curve: RecordingCurve::Linear });
    assert_eq!(time.keys[3].time_ms, 11000.0);
    assert_eq!(time.keys[3].value, RecordingValue::TimeMs(8800.0));

    let theme = launch.tags.iter().find(|t| t.id.as_deref() == Some("theme")).unwrap();
    assert_eq!(theme.range, RecordingRange { from_ms: Some(1200.0), to_ms: None });
    let vol = theme.track("volume").unwrap();
    assert_eq!(vol.keys[0], RecordingKey { time_ms: 9400.0, value: RecordingValue::Number(1.0), curve: RecordingCurve::Linear });
    assert_eq!(vol.keys[1].time_ms, 10400.0);
    assert_eq!(vol.keys[1].value, RecordingValue::Number(0.0));

    // Nested placement + physics spring and bounce spring.
    let nested = host.recordings.iter().find(|r| r.component == "NestedLaunch").unwrap();
    let nphone = nested.tags.iter().find(|t| t.id.as_deref() == Some("nested_phone")).unwrap();
    assert_eq!(
        nphone.place.parents,
        [
            RecordingParent { tag: "column".into(), id: Some("root_box".into()) },
            RecordingParent { tag: "column".into(), id: Some("nest".into()) },
        ]
    );
    assert_eq!(nphone.range, RecordingRange { from_ms: Some(500.0), to_ms: Some(3000.0) });
    assert_eq!(
        nphone.track("scale").unwrap().keys[0],
        RecordingKey {
            time_ms: 500.0,
            value: RecordingValue::Number(0.8),
            curve: RecordingCurve::SpringPhysics { stiffness: 170.0, damping: 26.0, mass: 1.0 },
        }
    );
    let ncam = nested.tags.iter().find(|t| t.id.as_deref() == Some("nested_cam")).unwrap();
    assert_eq!(
        ncam.track("zoom").unwrap().keys[0],
        RecordingKey { time_ms: 1000.0, value: RecordingValue::Number(1.2), curve: RecordingCurve::SpringBounce(0.4) }
    );
}

#[test]
fn a_held_key_with_no_curve_switches_at_its_time() {
    // A held value (the camera's `target`, a `boolean`) holds from its key to
    // the next: with no curve written, its progress switches at the next key's
    // time and does not ease toward it (UNIV-8213).
    let rec = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes switch_tl
  \"camera\"
    0s target=none
    2s target=\"title\"

component Switch
  view
    column width=360 height=640 animation=\"switch_tl\"
      recording-device id=\"phone\" take=departure
      recording-camera id=\"camera\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/switch.pr", rec)];
    let host = compile_host(&files, &[]);
    let cam = host.recordings[0].tags.iter().find(|t| t.id.as_deref() == Some("camera")).unwrap();
    let target = cam.track("target").unwrap();
    assert!(target.keys.iter().all(|key| key.curve == RecordingCurve::Hold), "{:?}", target.keys);
    let held = target.held.as_ref().unwrap();
    assert!(held.progress_keys.iter().all(|key| key.curve == RecordingCurve::Hold), "{:?}", held.progress_keys);
}

/// A recording's tags are keyed by the one block its root plays: a block an
/// inner element plays may key that element and the ordinary elements
/// beneath it, and a recording tag keyed there is refused, since the export
/// reads the root's block alone (UNIV-8213).
#[test]
fn a_recording_tag_keyed_from_an_inner_block_is_refused() {
    let rec = "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

keyframes shrink
  \"phone\"
    0s scale=1
    1s scale=0.8

component Launch
  view
    column width=360 height=640 animation=\"launch\"
      column animation=\"shrink\"
        recording-device id=\"phone\" take=departure
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", rec)];
    let refused = check_in(&files, &[], &[], "main").expect_err("a recording tag keyed from an inner block is refused");
    assert!(refused.refusals.iter().any(|refusal| refusal.id == "recording.animation" && refusal.message.contains("shrink")), "{:#?}", refused.refusals);
}

#[test]
fn held_value_progress_matches_older_form_target_key_and_target_progress_oracle() {
    // Independent oracle: mirrors `experience-editor-bridge/src/recording_tests.rs`
    // (`a_recordings_layers_key_custom_properties`):
    // - `target` at 1s (`none`, spring bounce 0.5), 2s (`"title"`, linear), 4s (`none`, linear):
    //   `target-key` holds (1000, 0, Hold), (2000, 1, Hold), (4000, 2, Hold);
    //   `target-progress` holds (1000, 0, SpringBounce(0.5)), (2000, 1, Linear), (4000, 2, Linear).
    // - Generalized to `boolean` (`muted`): same segment/progress structure.
    let rec = "\
use recording-device, recording-camera, recording-audio from \"nux/recording\"

keyframes oracle_tl
  \"camera\"
    1s target=none animation-timing-function=\"-primer-spring(0.5)\"
    2s target=\"title\" animation-timing-function=\"linear\"
    4s target=none animation-timing-function=\"linear\"
  \"theme\"
    1.5s muted=true animation-timing-function=\"ease-in-out\"
    3.5s muted=false animation-timing-function=\"linear\"

component Oracle
  view
    column width=360 height=640 animation=\"oracle_tl\"
      recording-device id=\"phone\" take=departure
      recording-camera id=\"camera\"
      recording-audio id=\"theme\" file=\"assets/vo.wav\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/oracle.pr", rec)];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    let oracle = &host.recordings[0];

    let cam = oracle.tags.iter().find(|t| t.id.as_deref() == Some("camera")).unwrap();
    let target = cam.track("target").unwrap();
    assert_eq!(
        target.held,
        Some(RecordingHeldProgress {
            segment_keys: vec![
                RecordingNumberKey { time_ms: 1000.0, value: 0.0, curve: RecordingCurve::Hold },
                RecordingNumberKey { time_ms: 2000.0, value: 1.0, curve: RecordingCurve::Hold },
                RecordingNumberKey { time_ms: 4000.0, value: 2.0, curve: RecordingCurve::Hold },
            ],
            progress_keys: vec![
                RecordingNumberKey { time_ms: 1000.0, value: 0.0, curve: RecordingCurve::SpringBounce(0.5) },
                RecordingNumberKey { time_ms: 2000.0, value: 1.0, curve: RecordingCurve::Linear },
                RecordingNumberKey { time_ms: 4000.0, value: 2.0, curve: RecordingCurve::Linear },
            ],
        })
    );

    let theme = oracle.tags.iter().find(|t| t.id.as_deref() == Some("theme")).unwrap();
    let muted = theme.track("muted").unwrap();
    let ease_in_out = RecordingCurve::Cubic { x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 };
    assert_eq!(
        muted.held,
        Some(RecordingHeldProgress {
            segment_keys: vec![
                RecordingNumberKey { time_ms: 1500.0, value: 0.0, curve: RecordingCurve::Hold },
                RecordingNumberKey { time_ms: 3500.0, value: 1.0, curve: RecordingCurve::Hold },
            ],
            progress_keys: vec![
                RecordingNumberKey { time_ms: 1500.0, value: 0.0, curve: ease_in_out },
                RecordingNumberKey { time_ms: 3500.0, value: 1.0, curve: RecordingCurve::Linear },
            ],
        })
    );
}

#[test]
fn a_recordings_block_is_found_however_its_animation_is_spaced() {
    // `animation = "launch"`, spaced as the reader accepts it, names the
    // recording's block as `animation="launch"` does, so its tag keys are
    // checked as the recording's and not as an element's (UNIV-8213).
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    for written in ["animation = \"launch\"", "animation =\"launch\"", "animation= \"launch\""] {
        let recording = format!(
            "\
use recording-device from \"nux/recording\"

keyframes launch
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column width=360 height=640 {written}
      recording-device id=\"phone\" take=departure
"
        );
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", recording.as_str())];
        check_in(&files, &[], &[], "main").unwrap_or_else(|refused| panic!("{written}: the recording's block must check as its own:\n{}", refused.text(&files)));
    }
}

#[test]
fn broken_recording_keyframes_and_shared_shipped_keyframes_are_refused() {
    // 1. Recording-only keyframes blocks with check errors (non-keyable attribute,
    //    unknown target, bad work area) and body read errors are refused.
    let broken_rec_keys = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes broken_check_tl  work-end=99s
  \"phone\"
    0s spin=10 look=\"flat\"
    2s rotate-y=\"not-a-number\"
  \"cam\"
    1s target=\"does_not_exist\"

keyframes broken_read_tl
  \"phone\"
    0s rotate-y=@@@ \"unclosed

component BrokenKeysA
  view
    column width=360 height=640 animation=\"broken_check_tl\"
      recording-device id=\"phone\" take=departure
      recording-camera id=\"cam\"

component BrokenKeysB
  view
    column width=360 height=640 animation=\"broken_read_tl\"
      recording-device id=\"phone\" take=departure
";
    let files = [("main.pr", MAIN), ("welcome.pr", WELCOME), ("recordings/broken_keys.pr", broken_rec_keys)];
    assert!(check_in(&files, &[], &[], "main").is_err());

    // 2. A broken keyframes block played by a shipped component and a
    //    recording is refused as the shipped component's.
    let broken_shipped = "\
keyframes shared_broken
  0s bogus=1
  1s opacity=1

component Welcome
  props
    close: action

  view
    column animation=\"shared_broken\"
      text \"Ten quiet minutes\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
";
    let rec_sharing = "\
use recording-device from \"nux/recording\"

component SharingRec
  view
    column width=360 height=640 animation=\"shared_broken\"
      recording-device id=\"phone\" take=departure
";
    let files_shared = [
        ("main.pr", MAIN),
        ("welcome.pr", broken_shipped),
        ("recordings/share.pr", rec_sharing),
    ];
    let err = check_in(&files_shared, &[], &[], "main").expect_err("shipped keyframes must be refused");
    assert!(err.refusals.iter().any(|r| r.id == "keyframes.property"), "{:?}", err.refusals);
}

#[test]
fn every_accepted_recording_check_combination_goes_through_emitter() {
    // Covers every accepted combination from piece 5:
    // 1. One of each tag (with .m4a, .mp3, .wav, .ogg, and uppercase .WAV audio files, fps=30 and fps=60)
    // 2. A `look="flat"` device with all allowed written and keyed attributes + 2D camera
    // 3. A `look="none"` device with all allowed written and keyed attributes + 2D camera
    // 4. Two devices with `target-device=` (written and keyed `target`), and boundary numeric values
    let rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

keyframes flat_tl
  \"flat_phone\"
    0s translate-x=-12 translate-y=8 rotate=-4 scale=0.9 opacity=0 time=0s animation-timing-function=\"linear\"
    2s translate-x=0 translate-y=0 rotate=0 scale=1 opacity=1 time=2s
  \"flat_cam\"
    0s roll=-2 pan-x=10 pan-y=-5 zoom=1.25 target=none target-framing=0 target-strength=0 animation-timing-function=\"ease-in-out\"
    2s roll=0 pan-x=0 pan-y=0 zoom=1 target=\"title\" target-framing=1 target-strength=1
  \"flat_audio\"
    0s volume=0 playback-rate=0.5 current-time=0s animation-timing-function=\"linear\"
    1.5s volume=1 playback-rate=1.5 current-time=1.5s
    2s volume=0.5

component FlatRecording
  view
    column width=360 height=640 animation=\"flat_tl\"
      recording-device id=\"flat_phone\" take=departure look=\"flat\" translate-x=4 translate-y=-4 rotate=2 scale=0.95 opacity=0.9 time=0s
      recording-camera id=\"flat_cam\" roll=1 pan-x=2 pan-y=-2 zoom=1.1 target=\"title\" target-framing=0.5 target-strength=1
      recording-audio id=\"flat_audio\" file=\"assets/theme.m4a\" volume=0.8 playback-rate=1
      recording-export fps=30

keyframes none_tl
  \"bare_app\"
    0s translate-x=5 translate-y=-5 scale=0.8 opacity=0.5 time=0s animation-timing-function=\"ease-in-out\"
    2s translate-x=0 translate-y=0 scale=1 opacity=1 time=2s
  \"bare_audio\"
    0s current-time=200ms

component NoneRecording
  view
    column width=430 height=932 animation=\"none_tl\"
      recording-device id=\"bare_app\" take=departure look=\"none\" translate-x=0 translate-y=0 scale=1 opacity=1 time=0s
      recording-camera id=\"bare_cam\" zoom=1.2 target=none
      recording-audio id=\"bare_audio\" file=\"assets/vo.mp3\"
      recording-audio id=\"sfx\" file=\"assets/ding.ogg\"
      recording-audio id=\"alt\" file=\"assets/ALT.WAV\"
      recording-export fps=60

keyframes two_dev_tl
  \"cam\"
    0s target=none yaw=-10 pitch=5 focal-length=35 aperture=0 focus=-50 animation-timing-function=\"ease-in-out\"
    2s target=\"title\" yaw=0 pitch=0 focal-length=50 aperture=2.8 focus=100
    3s target=none

component TwoDevices
  view
    column width=1920 height=1080 animation=\"two_dev_tl\"
      recording-device id=\"phone\" take=departure look=\"3d\"
      recording-device id=\"tablet\" take=departure look=\"flat\"
      recording-camera id=\"cam\" target=\"title\" target-device=\"phone\" aperture=0
      recording-export fps=60
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let assets = [
        Asset { path: "assets/theme.m4a", kind: AssetKind::Other, bytes: 1024 },
        Asset { path: "assets/vo.mp3", kind: AssetKind::Other, bytes: 1024 },
        Asset { path: "assets/ding.ogg", kind: AssetKind::Other, bytes: 1024 },
        Asset { path: "assets/ALT.WAV", kind: AssetKind::Other, bytes: 1024 },
    ];
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/accepted.pr", rec)];
    let host = compile_host(&files, &assets);
    assert!(host.warnings.is_empty(), "unexpected warnings: {:?}", host.warnings);
    assert_eq!(host.recordings.len(), 3);

    let flat = host.recordings.iter().find(|r| r.component == "FlatRecording").expect("FlatRecording");
    let flat_dev = flat.tags.iter().find(|t| t.id.as_deref() == Some("flat_phone")).unwrap();
    assert_eq!(flat_dev.attribute("look"), Some(&RecordingValue::Choice("flat".into())));
    assert_eq!(flat_dev.attribute("rotate"), Some(&RecordingValue::Number(2.0)));
    assert!(flat_dev.track("rotate").is_some());
    assert!(flat_dev.track("time").is_some());
    let flat_audio = flat.tags.iter().find(|t| t.id.as_deref() == Some("flat_audio")).unwrap();
    assert_eq!(flat_audio.attribute("file"), Some(&RecordingValue::File("assets/theme.m4a".into())));
    assert_eq!(flat_audio.track("current-time").unwrap().keys.len(), 2);

    let none = host.recordings.iter().find(|r| r.component == "NoneRecording").expect("NoneRecording");
    let bare = none.tags.iter().find(|t| t.id.as_deref() == Some("bare_app")).unwrap();
    assert_eq!(bare.attribute("look"), Some(&RecordingValue::Choice("none".into())));
    assert_eq!(
        bare.tracks.iter().map(|t| t.attribute.as_str()).collect::<Vec<_>>(),
        ["translate-x", "translate-y", "scale", "opacity", "time"]
    );
    assert_eq!(none.tags.iter().filter(|t| t.tag == "recording-audio").count(), 3);

    let two = host.recordings.iter().find(|r| r.component == "TwoDevices").expect("TwoDevices");
    assert_eq!(two.tags.iter().filter(|t| t.tag == "recording-device").count(), 2);
    let cam = two.tags.iter().find(|t| t.id.as_deref() == Some("cam")).unwrap();
    assert_eq!(cam.attribute("target-device"), Some(&RecordingValue::Id(Some("phone".into()))));
    assert_eq!(cam.attribute("target"), Some(&RecordingValue::ElementId(Some("title".into()))));
    assert_eq!(cam.attribute("aperture"), Some(&RecordingValue::Number(0.0)));
    assert_eq!(cam.track("target").unwrap().keys.len(), 3);
}

#[test]
fn every_recording_check_refusal_is_refused() {
    // Every piece 5 refusal (written and keyed) in a recording fails the
    // check, and so stops publish like any other refusal.
    let assets = [Asset { path: "assets/bad.flac", kind: AssetKind::Other, bytes: 1024 }];
    let cases: [(&str, &str); 9] = [
        (
            "camera.one",
            "use recording-device, recording-camera from \"nux/recording\"\nkeyframes tl\n  0s opacity=1\n  2s opacity=1\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"c1\"\n      recording-camera id=\"c2\"\n",
        ),
        (
            "export.one",
            "use recording-device, recording-export from \"nux/recording\"\nkeyframes tl\n  0s opacity=1\n  2s opacity=1\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n      recording-export fps=60\n      recording-export fps=30\n",
        ),
        (
            "export.fps",
            "use recording-device, recording-export from \"nux/recording\"\nkeyframes tl\n  0s opacity=1\n  2s opacity=1\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n      recording-export fps=24\n",
        ),
        (
            "audio.kind",
            "use recording-device, recording-audio from \"nux/recording\"\nkeyframes tl\n  0s opacity=1\n  2s opacity=1\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n      recording-audio id=\"vo\" file=\"assets/bad.flac\"\n",
        ),
        (
            "camera.needs_3d",
            "use recording-device, recording-camera from \"nux/recording\"\nkeyframes tl\n  \"cam\"\n    0s yaw=-15\n    2s yaw=0\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure look=\"flat\"\n      recording-camera id=\"cam\" pitch=10\n",
        ),
        (
            "camera.target_device",
            "use recording-device, recording-camera from \"nux/recording\"\nkeyframes tl\n  \"cam\"\n    0s target=\"title\"\n    2s target=none\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"p1\" take=departure\n      recording-device id=\"p2\" take=departure\n      recording-camera id=\"cam\"\n",
        ),
        (
            "device.key_unused",
            "use recording-device from \"nux/recording\"\nkeyframes tl\n  \"phone\"\n    0s rotate-y=-18\n    2s rotate-y=0\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure look=\"none\" rotate=10\n",
        ),
        (
            "recording.time_curve",
            "use recording-device from \"nux/recording\"\nkeyframes tl\n  \"phone\"\n    0s time=0s\n    2s time=2s\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n",
        ),
        (
            "recording.value",
            "use recording-device, recording-camera from \"nux/recording\"\nkeyframes tl\n  \"phone\"\n    0s opacity=1.5 scale=0\n    2s opacity=1 scale=1\ncomponent Rec\n  view\n    column width=360 height=640 animation=\"tl\"\n      recording-device id=\"phone\" take=departure\n      recording-camera id=\"cam\" aperture=-2\n",
        ),
    ];

    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    for (expected_id, rec_src) in cases {
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/bad.pr", rec_src)];
        let err = check_in(&files, &assets, &[], "main").expect_err(expected_id);
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "{expected_id}: got {:?}",
            err.refusals.iter().map(|r| r.id).collect::<Vec<_>>()
        );
    }
}

/// Decoded standalone command-view plan helper for inspecting a
/// `RecordingArtboard`'s elements, tag objects, linear animation, and keyframes
/// with zero `.riv` bytes.
struct DecodedRecordingBoard {
    plan: primer_plan::Plan,
    component: primer_plan::ComponentId,
}

#[derive(Debug, PartialEq)]
enum DecodedKeyValue {
    Number(f32),
    Bool(bool),
    Uint(u32),
}

#[derive(Debug, PartialEq)]
enum DecodedInterp {
    Hold,
    Linear,
    Cubic { x1: f32, y1: f32, x2: f32, y2: f32 },
    SpringBounce(f32),
}

#[derive(Debug, PartialEq)]
struct DecodedKey {
    frame: u32,
    value: DecodedKeyValue,
    interp: DecodedInterp,
}

#[derive(Debug)]
struct DecodedLinearAnimation {
    name: String,
    fps: Option<u32>,
    duration: Option<u32>,
    enable_work_area: Option<bool>,
    work_start: Option<u32>,
    work_end: Option<u32>,
    /// `(target_element, target_object_position, property_key, keys)`.
    tracks: Vec<(primer_plan::ElementId, u32, u16, Vec<DecodedKey>)>,
}

impl DecodedRecordingBoard {
    fn of(artboard: &primer_compile::RecordingArtboard) -> Self {
        assert!(
            artboard.plan.starts_with(&primer_plan::bytes::PLAN_MAGIC),
            "recording artboard must carry an encoded PRMP command-view plan, not `.riv` bytes"
        );
        let tables = primer_plan::decode_plan(&artboard.plan).expect("recording artboard plan decodes");
        let plan = nux_machine::load_plan(tables, &primer_plan::Provides::nothing()).expect("recording artboard plan loads");
        Self { plan, component: artboard.component }
    }

    fn t(&self) -> &primer_plan::Tables {
        self.plan.tables()
    }

    fn prop_short_name(key: u16) -> Option<String> {
        let sym = primer_compile::engine_keys::property_symbol_for_key(key)?;
        sym.split("::").nth(1)?.strip_suffix("PropertyKey").map(str::to_owned)
    }

    fn type_name(kind: u16) -> String {
        primer_compile::engine_keys::type_symbol_for_key(kind).unwrap_or_default().to_owned()
    }

    fn component_elements(&self) -> Vec<(primer_plan::ElementId, &primer_plan::ElementRow)> {
        self.t()
            .elements
            .iter()
            .enumerate()
            .filter(|(_, el)| el.component == self.component)
            .map(|(i, el)| (primer_plan::ElementId(i as u32), el))
            .collect()
    }

    fn element_objects(&self, element: primer_plan::ElementId) -> &[primer_plan::ElementObjectRow] {
        let row = &self.t().elements[element.0 as usize];
        let start = row.objects.start as usize;
        let end = start + row.objects.len as usize;
        &self.t().element_objects[start..end]
    }

    fn object_constants(&self, obj: &primer_plan::ElementObjectRow) -> &[primer_plan::ConstantRow] {
        let start = obj.constants.start as usize;
        let end = start + obj.constants.len as usize;
        &self.t().constants[start..end]
    }

    fn element_of_object(&self, object: primer_plan::ObjectId) -> (primer_plan::ElementId, u32) {
        self.plan
            .made_object(self.component, object)
            .unwrap_or_else(|| panic!("object {object:?} missing from recording component {:?}", self.component))
    }

    fn element_parent(&self, element: primer_plan::ElementId) -> Option<primer_plan::ElementId> {
        match self.t().elements[element.0 as usize].at {
            primer_plan::ElementAt::Under { element: parent, .. } => Some(parent),
            primer_plan::ElementAt::Instance { .. } | primer_plan::ElementAt::Arm(_) => None,
        }
    }

    fn element_name(&self, element: primer_plan::ElementId) -> Option<&str> {
        let obj = self.element_objects(element).first()?;
        self.object_constants(obj).iter().find_map(|c| {
            if Self::prop_short_name(c.property).as_deref() == Some("name")
                && let primer_plan::EngineValue::Text(s) = c.value
            {
                self.t().string(s)
            } else {
                None
            }
        })
    }

    fn element_object_types(&self, element: primer_plan::ElementId) -> Vec<String> {
        self.element_objects(element).iter().map(|o| Self::type_name(o.kind)).collect()
    }

    fn element_css_double(&self, element: primer_plan::ElementId, short_name: &str) -> Option<f32> {
        let css = self.element_objects(element).iter().find(|o| Self::type_name(o.kind) == "LayoutCssStyleBase")?;
        self.object_constants(css).iter().find_map(|c| {
            if Self::prop_short_name(c.property).as_deref() == Some(short_name)
                && let primer_plan::EngineValue::Number(v) = c.value
            {
                Some(v)
            } else {
                None
            }
        })
    }

    fn find_element_by_name(&self, name: &str) -> primer_plan::ElementId {
        self.component_elements()
            .into_iter()
            .find(|&(el, _)| self.element_name(el) == Some(name))
            .map(|(el, _)| el)
            .unwrap_or_else(|| panic!("expected element named `{name}` in recording plan"))
    }

    fn find_element_by_text(&self, text: &str) -> Option<primer_plan::ElementId> {
        for (el, _) in self.component_elements() {
            for obj in self.element_objects(el) {
                if Self::type_name(obj.kind) == "TextValueRunBase" {
                    let matches = self.object_constants(obj).iter().any(|c| {
                        Self::prop_short_name(c.property).as_deref() == Some("text")
                            && matches!(c.value, primer_plan::EngineValue::Text(s) if self.t().string(s) == Some(text))
                    });
                    if matches {
                        return Some(el);
                    }
                }
            }
        }
        None
    }

    fn all_object_types(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (el, _) in self.component_elements() {
            for obj in self.element_objects(el) {
                out.push(Self::type_name(obj.kind));
            }
        }
        for motion in self.t().motions_of(self.component) {
            let start = motion.parts.start as usize;
            let end = start + motion.parts.len as usize;
            for part in &self.t().motion_parts[start..end] {
                out.push(Self::type_name(part.kind));
            }
        }
        out
    }

    fn linear_animations(&self) -> Vec<DecodedLinearAnimation> {
        use primer_plan::EngineValue as EV;
        let t = self.t();
        let first_motion = t.motions.partition_point(|row| row.component < self.component);
        let mut out = Vec::new();
        for (idx, motion) in t.motions_of(self.component).iter().enumerate() {
            let motion_id = primer_plan::MotionId((first_motion + idx) as u32);
            let parts = t.motion_parts_of(motion_id).expect("motion parts");
            let def_part = &parts[motion.definition as usize];
            if Self::type_name(def_part.kind) != "LinearAnimationBase" {
                continue;
            }
            let part_consts = |pos: usize| -> &[primer_plan::ConstantRow] {
                let part_id = primer_plan::MotionPartId(motion.parts.start + pos as u32);
                t.motion_constants_of(part_id).expect("motion part constants")
            };
            let const_of = |pos: usize, short: &str| -> Option<&EV> {
                part_consts(pos)
                    .iter()
                    .find(|c| Self::prop_short_name(c.property).as_deref() == Some(short))
                    .map(|c| &c.value)
            };
            let name = match const_of(motion.definition as usize, "name") {
                Some(EV::Text(s)) => t.string(*s).unwrap_or("").to_owned(),
                _ => String::new(),
            };
            let fps = match const_of(motion.definition as usize, "fps") {
                Some(EV::Unsigned(v)) => Some(*v),
                _ => None,
            };
            let duration = match const_of(motion.definition as usize, "duration") {
                Some(EV::Unsigned(v)) => Some(*v),
                _ => None,
            };
            let enable_work_area = match const_of(motion.definition as usize, "enableWorkArea") {
                Some(EV::Bool(v)) => Some(*v),
                _ => None,
            };
            let work_start = match const_of(motion.definition as usize, "workStart") {
                Some(EV::Unsigned(v)) => Some(*v),
                _ => None,
            };
            let work_end = match const_of(motion.definition as usize, "workEnd") {
                Some(EV::Unsigned(v)) => Some(*v),
                _ => None,
            };

            let target_rows = t.motion_targets_of(motion_id).expect("motion targets");
            let mut tracks = Vec::new();
            let mut cur_target: Option<(primer_plan::ElementId, u32)> = None;
            let mut cur_prop: Option<u16> = None;
            let mut cur_keys: Vec<DecodedKey> = Vec::new();
            let flush = |tracks: &mut Vec<(primer_plan::ElementId, u32, u16, Vec<DecodedKey>)>,
                         target: &Option<(primer_plan::ElementId, u32)>,
                         prop: &mut Option<u16>,
                         keys: &mut Vec<DecodedKey>| {
                if let (Some((el, pos)), Some(p)) = (*target, *prop) {
                    tracks.push((el, pos, p, std::mem::take(keys)));
                }
                *prop = None;
            };
            for (pos, part) in parts.iter().enumerate().skip(motion.definition as usize + 1) {
                let ty = Self::type_name(part.kind);
                match ty.as_str() {
                    "KeyedObjectBase" => {
                        flush(&mut tracks, &cur_target, &mut cur_prop, &mut cur_keys);
                        cur_target = match const_of(pos, "objectId") {
                            Some(EV::Unsigned(slot)) => match target_rows[*slot as usize].target {
                                primer_plan::MotionTarget::Made { element, position } => Some((element, position)),
                                _ => None,
                            },
                            _ => None,
                        };
                    }
                    "KeyedPropertyBase" => {
                        flush(&mut tracks, &cur_target, &mut cur_prop, &mut cur_keys);
                        cur_prop = match const_of(pos, "propertyKey") {
                            Some(EV::Unsigned(k)) => Some(*k as u16),
                            _ => None,
                        };
                    }
                    "KeyFrameDoubleBase" | "KeyFrameBoolBase" | "KeyFrameUintBase" => {
                        let frame = match const_of(pos, "frame") {
                            Some(EV::Unsigned(f)) => *f,
                            _ => 0,
                        };
                        let value = match (ty.as_str(), const_of(pos, "value")) {
                            ("KeyFrameDoubleBase", Some(EV::Number(v))) => DecodedKeyValue::Number(*v),
                            ("KeyFrameBoolBase", Some(EV::Bool(v))) => DecodedKeyValue::Bool(*v),
                            ("KeyFrameUintBase", Some(EV::Unsigned(v))) => DecodedKeyValue::Uint(*v),
                            other => panic!("unexpected keyframe value {other:?}"),
                        };
                        let interp_type = match const_of(pos, "interpolationType") {
                            Some(EV::Unsigned(v)) => *v,
                            _ => 0,
                        };
                        let interp = match interp_type {
                            0 => DecodedInterp::Hold,
                            1 => DecodedInterp::Linear,
                            2 => {
                                let Some(EV::Object(interp_pos)) = const_of(pos, "interpolatorId") else {
                                    panic!("missing interpolatorId on cubic/spring keyframe");
                                };
                                let ip = *interp_pos as usize;
                                match Self::type_name(parts[ip].kind).as_str() {
                                    "CubicEaseInterpolatorBase" => {
                                        let num = |k: &str| match const_of(ip, k) {
                                            Some(EV::Number(v)) => *v,
                                            _ => 0.0,
                                        };
                                        DecodedInterp::Cubic { x1: num("x1"), y1: num("y1"), x2: num("x2"), y2: num("y2") }
                                    }
                                    "SpringInterpolatorBase" => {
                                        let bounce = match const_of(ip, "bounce") {
                                            Some(EV::Number(v)) => *v,
                                            _ => 0.0,
                                        };
                                        DecodedInterp::SpringBounce(bounce)
                                    }
                                    other => panic!("unexpected interpolator type {other}"),
                                }
                            }
                            other => panic!("unexpected interpolationType {other}"),
                        };
                        cur_keys.push(DecodedKey { frame, value, interp });
                    }
                    _ => {}
                }
            }
            flush(&mut tracks, &cur_target, &mut cur_prop, &mut cur_keys);
            out.push(DecodedLinearAnimation {
                name,
                fps,
                duration,
                enable_work_area,
                work_start,
                work_end,
                tracks,
            });
        }
        out
    }
}

#[test]
fn recording_artboard_has_name_size_elements_and_tag_nodes() {
    let rec = "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

keyframes launch
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    column id=\"stage\" width=1920 height=1080 animation=\"launch\"
      text \"Hello world\" id=\"headline\"
      recording-device id=\"phone\" take=departure width=390 height=844
      recording-camera id=\"cam\"
      recording-audio id=\"vo\" file=\"assets/vo.wav\"
      recording-export fps=60
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", rec)];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    assert_eq!(host.recordings.len(), 1);
    let compiled = &host.recordings[0];

    assert_eq!(compiled.artboard.name, "rec_Launch");
    assert!(!compiled.artboard.plan.is_empty());

    let board = DecodedRecordingBoard::of(&compiled.artboard);
    let all_types = board.all_object_types();
    assert!(!all_types.iter().any(|ty| ty == "StateMachineBase"), "recording artboard needs no state machine");
    assert!(!all_types.iter().any(|ty| ty.starts_with("CustomProperty")), "command-view recording must emit zero legacy CustomProperty records");

    let stage_el = board.find_element_by_name("stage");
    assert_eq!(board.element_css_double(stage_el, "width"), Some(1920.0));
    assert_eq!(board.element_css_double(stage_el, "height"), Some(1080.0));

    // Ordinary elements (`text`) are present in the recording artboard.
    assert!(
        board.find_element_by_text("Hello world").is_some(),
        "recording artboard must draw ordinary text elements"
    );

    // One command-made node per tag, named beside the tag in `CompiledRecording::tags`, drawing nothing.
    assert_eq!(compiled.tags.len(), 4);
    for tag in &compiled.tags {
        let (el, pos) = board.element_of_object(tag.node.object);
        assert_eq!(pos, 0, "tag {} object must point to its LayoutComponentBase root", tag.tag);
        let obj_types = board.element_object_types(el);
        assert_eq!(obj_types.first().map(String::as_str), Some("LayoutComponentBase"));
        assert_eq!(board.element_name(el), Some(tag.node.name.as_str()));
        assert!(obj_types.iter().any(|ty| ty == "LayoutCssStyleBase"), "tag {} node must carry a LayoutCssStyleBase", tag.tag);
        assert!(
            !obj_types.iter().any(|ty| matches!(ty.as_str(), "FillBase" | "StrokeBase" | "TextBase" | "ShapeBase")),
            "tag {} node must draw nothing, got {obj_types:?}",
            tag.tag
        );
    }
    assert_eq!(compiled.tags[0].node.name, "phone");
    assert_eq!(compiled.tags[1].node.name, "cam");
    assert_eq!(compiled.tags[2].node.name, "vo");
    assert_eq!(compiled.tags[3].node.name, "recording-export#3");
}

/// Verifies recording tag tracks, held-progress segments, curves (cubic, bounce
/// spring, physics spring), and `from=`/`to=` ranges on `CompiledRecording::tags`
/// alongside the command-view plan's root `LinearAnimation` timing metadata
/// (with zero legacy `CustomProperty*` records).
#[test]
fn recording_artboard_custom_properties_and_keys_match_oracle() {
    let rec = "\
use recording-device, recording-camera, recording-audio from \"nux/recording\"

keyframes launch  work-start=500ms  work-end=4.5s
  \"phone\"  from=1s
    1s  rotate-y=-18  animation-timing-function=\"ease-out\"
    2s  rotate-y=0
  \"phone_time\"  from=1s
    1s  time=0s  animation-timing-function=\"linear\"
    3s  time=2.5s
  \"cam\"
    1s  target=none  aperture=2.8  animation-timing-function=\"-primer-spring(0.5)\"
    2s  target=\"title\"  aperture=0  animation-timing-function=\"linear\"
    3s  focal-length=50  animation-timing-function=\"-primer-spring(170, 26, 1)\"
    4s  target=none  focal-length=85  animation-timing-function=\"linear\"
    5s  focal-length=85
  \"theme\"  from=500ms  to=5s
    3s  muted=true

component Launch
  view
    column width=1920 height=1080 animation=\"launch linear\"
      recording-device id=\"phone\" take=departure rotate-x=10
      recording-device id=\"phone_time\" take=departure
      recording-camera id=\"cam\" focal-length=85 target-device=\"phone\"
      recording-audio id=\"theme\" file=\"assets/vo.wav\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", rec)];
    let host = compile_host(&files, &[AUDIO_ASSET]);
    let compiled = &host.recordings[0];
    let board = DecodedRecordingBoard::of(&compiled.artboard);

    // One standalone command-view LinearAnimation named after the keyframes block, with its work area.
    let timelines = board.linear_animations();
    assert_eq!(timelines.len(), 1, "expected exactly one standalone LinearAnimation");
    let tl = &timelines[0];
    assert_eq!(tl.name, "launch");
    assert_eq!(tl.fps, Some(1000));
    assert_eq!(tl.duration, Some(5000));
    assert_eq!(tl.enable_work_area, Some(true));
    assert_eq!(tl.work_start, Some(500));
    assert_eq!(tl.work_end, Some(4500));
    assert!(
        !board.all_object_types().iter().any(|ty| ty.starts_with("CustomProperty")),
        "command-view recording artboard must not emit legacy CustomProperty records"
    );

    // 1. `phone`: `rotate-y` (degrees, ease-out -> linear) and `from=1s`.
    let phone = compiled.tags.iter().find(|t| t.id.as_deref() == Some("phone")).unwrap();
    assert_eq!(phone.range, RecordingRange { from_ms: Some(1000.0), to_ms: None });
    assert_eq!(
        phone.track("rotate-y").unwrap().keys,
        vec![
            RecordingKey { time_ms: 1000.0, value: RecordingValue::Number(-18.0), curve: RecordingCurve::Cubic { x1: 0.0, y1: 0.0, x2: 0.58, y2: 1.0 } },
            RecordingKey { time_ms: 2000.0, value: RecordingValue::Number(0.0), curve: RecordingCurve::Linear },
        ]
    );

    // 2. `phone_time`: `time` in ms (0 -> 2500, linear).
    let phone_time = compiled.tags.iter().find(|t| t.id.as_deref() == Some("phone_time")).unwrap();
    assert_eq!(
        phone_time.track("time").unwrap().keys,
        vec![
            RecordingKey { time_ms: 1000.0, value: RecordingValue::TimeMs(0.0), curve: RecordingCurve::Linear },
            RecordingKey { time_ms: 3000.0, value: RecordingValue::TimeMs(2500.0), curve: RecordingCurve::Linear },
        ]
    );

    // 3. `cam`: `target` held progress with bounce spring, `aperture`, and physics spring on `focal-length`.
    let cam = compiled.tags.iter().find(|t| t.id.as_deref() == Some("cam")).unwrap();
    let target_track = cam.track("target").unwrap();
    assert_eq!(
        target_track.keys.iter().map(|k| &k.value).collect::<Vec<_>>(),
        vec![
            &RecordingValue::ElementId(None),
            &RecordingValue::ElementId(Some("title".into())),
            &RecordingValue::ElementId(None),
        ]
    );
    let target_held = target_track.held.as_ref().expect("target has RecordingHeldProgress");
    assert_eq!(
        target_held.progress_keys,
        vec![
            RecordingNumberKey { time_ms: 1000.0, value: 0.0, curve: RecordingCurve::SpringBounce(0.5) },
            RecordingNumberKey { time_ms: 2000.0, value: 1.0, curve: RecordingCurve::Linear },
            RecordingNumberKey { time_ms: 4000.0, value: 2.0, curve: RecordingCurve::Linear },
        ]
    );
    assert_eq!(
        cam.track("focal-length").unwrap().keys,
        vec![
            RecordingKey {
                time_ms: 3000.0,
                value: RecordingValue::Number(50.0),
                curve: RecordingCurve::SpringPhysics { stiffness: 170.0, damping: 26.0, mass: 1.0 },
            },
            RecordingKey { time_ms: 4000.0, value: RecordingValue::Number(85.0), curve: RecordingCurve::Linear },
            RecordingKey { time_ms: 5000.0, value: RecordingValue::Number(85.0), curve: RecordingCurve::Linear },
        ]
    );

    // 4. `theme`: `from=500ms to=5s` and held boolean `muted`.
    let theme = compiled.tags.iter().find(|t| t.id.as_deref() == Some("theme")).unwrap();
    assert_eq!(theme.range, RecordingRange { from_ms: Some(500.0), to_ms: Some(5000.0) });
    let muted_held = theme.track("muted").unwrap().held.as_ref().expect("muted has RecordingHeldProgress");
    assert_eq!(muted_held.segment_keys, vec![RecordingNumberKey { time_ms: 3000.0, value: 0.0, curve: RecordingCurve::Hold }]);
    assert_eq!(muted_held.progress_keys, vec![RecordingNumberKey { time_ms: 3000.0, value: 0.0, curve: RecordingCurve::Hold }]);
}

#[test]
fn recording_with_text_keyed_over_phone_keys_text_in_artboard() {
    let rec = "\
use recording-device from \"nux/recording\"

keyframes launch
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s
  \"caption\"  from=500ms  to=2.5s
    500ms  opacity=0  animation-timing-function=\"linear\"
    1s     opacity=1
    2.5s   opacity=0

component Launch
  view
    stack width=1080 height=1920 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      text \"Speak before you land.\" id=\"caption\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/launch.pr", rec)];
    let host = compile_host(&files, &[]);
    let compiled = &host.recordings[0];
    let board = DecodedRecordingBoard::of(&compiled.artboard);

    let timelines = board.linear_animations();
    assert_eq!(timelines.len(), 1);
    let tracks = &timelines[0].tracks;

    let caption_el = board
        .find_element_by_text("Speak before you land.")
        .expect("caption text run in artboard");
    let caption_tracks: Vec<_> = tracks.iter().filter(|(el, _, _, _)| *el == caption_el).collect();
    assert!(
        caption_tracks.iter().any(|(_, _, _, keys)| {
            keys.iter().any(|k| k.frame == 500 && k.value == DecodedKeyValue::Number(0.0))
                && keys.iter().any(|k| k.frame == 1000 && k.value == DecodedKeyValue::Number(1.0))
        }),
        "caption opacity must be keyed in the recording's command linear animation; got {caption_tracks:?}"
    );
    assert!(
        caption_tracks.iter().any(|(_, _, _, keys)| {
            keys.iter().any(|k| k.frame == 0 && matches!(k.value, DecodedKeyValue::Uint(_)) && k.interp == DecodedInterp::Hold)
                && keys.iter().any(|k| k.frame == 500 && matches!(k.value, DecodedKeyValue::Uint(_)))
                && keys.iter().any(|k| k.frame == 2500 && matches!(k.value, DecodedKeyValue::Uint(_)))
        }),
        "caption from/to visibility must be keyed in the recording's command linear animation; got {caption_tracks:?}"
    );
    // And `phone` resolves to its command-made LayoutComponent node while its `time` track lives on `compiled.tags[0]`.
    let phone = &compiled.tags[0];
    let (phone_el, phone_pos) = board.element_of_object(phone.node.object);
    assert_eq!(phone_pos, 0);
    assert_eq!(board.element_name(phone_el), Some("phone"));
    assert!(phone.track("time").is_some());
}

#[test]
fn recording_artboard_places_tag_beneath_root_and_beneath_nested_column() {
    let rec = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes tl_root
  \"phone_root\"
    0s  time=0s  animation-timing-function=\"linear\"
    2s  time=2s

keyframes tl_nested
  \"phone_nested\"
    0s  time=0s  animation-timing-function=\"linear\"
    2s  time=2s

component RootPlacement
  view
    column id=\"stage\" width=1080 height=1920 animation=\"tl_root\"
      recording-device id=\"phone_root\" take=departure
      recording-camera id=\"cam_root\"

component NestedPlacement
  view
    column id=\"stage\" width=1080 height=1920 animation=\"tl_nested\"
      column id=\"nest\"
        recording-device id=\"phone_nested\" take=departure
        recording-camera id=\"cam_nested\"
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/place.pr", rec)];
    let host = compile_host(&files, &[]);
    assert_eq!(host.recordings.len(), 2);

    // Direct child of root `column`: parent is the root box (which sits at Instance root).
    let root_rec = host.recordings.iter().find(|r| r.component == "RootPlacement").unwrap();
    let root_board = DecodedRecordingBoard::of(&root_rec.artboard);
    let root_stage = root_board.element_parent(root_board.element_of_object(root_rec.tags[0].node.object).0).unwrap();
    assert_eq!(root_board.element_parent(root_stage), None, "root tag parent must be the root column");
    assert_eq!(
        root_board.element_parent(root_board.element_of_object(root_rec.tags[1].node.object).0),
        Some(root_stage),
        "second root tag shares the root column parent"
    );

    // Nested beneath inner `column`: parent is the nested column, whose parent is the root column.
    let nested_rec = host.recordings.iter().find(|r| r.component == "NestedPlacement").unwrap();
    let nested_board = DecodedRecordingBoard::of(&nested_rec.artboard);
    let nest_box = nested_board.element_parent(nested_board.element_of_object(nested_rec.tags[0].node.object).0).unwrap();
    let outer_box = nested_board.element_parent(nest_box).unwrap();
    assert_ne!(nest_box, outer_box);
    assert_eq!(nested_board.element_parent(outer_box), None, "nested tag's grandparent must be the root column");
    assert_eq!(
        nested_board.element_parent(nested_board.element_of_object(nested_rec.tags[1].node.object).0),
        Some(nest_box),
        "second nested tag shares the nested column parent"
    );
}

/// A recording that uses a component with no view, directly, compiles its
/// standalone command-view plan (UNIV-8240 / UNIV-8873).
#[test]
fn a_recording_that_uses_a_component_with_no_view_compiles_its_artboard() {
    let rec = "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component Blank
  state count = 0

component UsesBlank
  view
    column width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      Blank()
";
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/blank.pr", rec)];
    let host = compile_host(&files, &[]);
    let rec = host.recordings.iter().find(|r| r.component == "UsesBlank").expect("the recording compiles");
    assert_eq!(rec.artboard.name, "rec_UsesBlank");
    let board = DecodedRecordingBoard::of(&rec.artboard);
    let (phone_el, _) = board.element_of_object(rec.tags[0].node.object);
    assert_eq!(board.element_name(phone_el), Some("phone"));
    // The placed `Blank()` region must be seated after `phone`'s plan ObjectId.
    let regions = board.t().regions_of(rec.artboard.component).expect("regions");
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].seat, Some(primer_plan::Seat { after: Some(rec.tags[0].node.object), order: 1 }));
}

/// Every recording tag inside any `if`, `else if`, `else`, or `match` arm, at
/// any nesting depth, is unconditionally refused by `check/tags.rs` with
/// `tag.inside` (`in_side > 0`), so two recording tags in different conditional
/// arms cannot reach the emitter (UNIV-8240).
#[test]
fn recording_tags_inside_if_or_match_arms_are_refused_with_tag_inside() {
    let cases = [
        (
            "two tags in if and else arms beneath columns",
            "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component Arms
  state show = true
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      if show
        column
          recording-device id=\"pa\" take=departure
      else
        column
          recording-device id=\"pb\" take=departure
",
            2usize,
        ),
        (
            "deeply nested box inside if and else-if arms",
            "\
use recording-device, recording-camera from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component DeepArms
  state a = true
  state b = false
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      if a
        column
          row
            stack
              recording-device id=\"pa\" take=departure
      else if b
        column
          row
            recording-camera id=\"cam\"
      else
        text \"none\"
",
            2usize,
        ),
        (
            "tags in match cases beneath columns",
            "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component MatchArms
  state mode: option<string> = some(\"a\")
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      match mode
        case some(v)
          column
            row
              text v
              recording-device id=\"pa\" take=departure
        case none
          column
            recording-device id=\"pb\" take=departure
",
            2usize,
        ),
        (
            "a tag directly in a match case",
            "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component MatchDirect
  state mode: option<string> = some(\"a\")
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      match mode
        case some(v)
          text v
        case none
          recording-device id=\"pb\" take=departure
",
            1usize,
        ),
    ];
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    for (label, rec, expected_count) in cases {
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/arms.pr", rec)];
        let Err(refused) = check_in(&files, &[], &[], "main") else {
            panic!("{label}: must be refused by tag.inside");
        };
        let ids: Vec<&str> = refused.refusals.iter().map(|r| r.id).collect();
        assert_eq!(ids, vec!["tag.inside"; expected_count], "{label}: expected {expected_count} tag.inside refusals, got {ids:?}");
    }
}

/// A recording tag beneath an `if`, in a `match` case or in a `for` row is
/// either refused by the checker or drawn beneath the element it was written
/// in. The emitter never moves a tag it cannot place to the artboard's top:
/// that is a fault (UNIV-8160).
#[test]
fn a_recording_tag_beneath_an_if_a_match_or_a_for_is_refused_or_drawn_in_place() {
    let cases = [
        ("an `if` that is the first child", "      if show\n        column id=\"wrap\"\n          recording-device id=\"phone\" take=departure\n", Some("wrap")),
        (
            "an `if` after a `text`",
            "      text \"Hi\" id=\"hi\"\n      if show\n        column id=\"wrap\"\n          recording-device id=\"phone\" take=departure\n",
            Some("wrap"),
        ),
        ("a tag written directly in an `if`", "      text \"Hi\" id=\"hi\"\n      if show\n        recording-device id=\"phone\" take=departure\n", None),
        (
            "a `match` case",
            "      text \"Hi\" id=\"hi\"\n      match mode\n        case \"a\"\n          column id=\"wrap\"\n            recording-device id=\"phone\" take=departure\n        case \"b\"\n          text \"B\"\n",
            Some("wrap"),
        ),
        ("a `for` row", "      for n in [1, 2] key=n\n        column id=\"wrap\"\n          recording-device id=\"phone\" take=departure\n", Some("wrap")),
    ];
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let mut said = Vec::new();
    for (label, body, holder) in cases {
        let rec = format!(
            "use recording-device from \"nux/recording\"\n\nkeyframes launch\n  0s opacity=1\n  3s opacity=1\n\ncomponent Placed\n  state show = true\n  state mode = \"a\"\n  view\n    column id=\"stage\" width=360 height=640 animation=\"launch\"\n{body}"
        );
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/placed.pr", rec.as_str())];
        let checked = match check_in(&files, &[], &[], "main") {
            Ok(checked) => checked,
            Err(refused) => {
                said.push(format!("{label}: refused {:?}", refused.refusals.iter().map(|r| r.id).collect::<Vec<_>>()));
                continue;
            }
        };
        let host = emit_for_host(&checked, &files, &HEADER).unwrap_or_else(|refused| panic!("{label}: a checked recording emits:\n{}", refused.text(&files)));
        let rec = &host.recordings[0];
        let board = DecodedRecordingBoard::of(&rec.artboard);
        let parent = board
            .element_parent(board.element_of_object(rec.tags[0].node.object).0)
            .unwrap_or_else(|| panic!("{label}: the tag's node has a parent"));
        let expected = holder.unwrap_or("stage");
        assert_eq!(board.element_name(parent), Some(expected), "{label}: the tag is drawn beneath `{expected}`");
        said.push(format!("{label}: drawn beneath {expected}"));
    }
    eprintln!("{}", said.join("\n"));
}

/// A removed engine library tag (such as `text-motion`) must not shift
/// recording host-tag parent matching or sibling child order in `emit/scene.rs`
/// (UNIV-8240 round 2, Finding 1).
#[test]
fn a_recording_tag_after_a_removed_engine_tag_stays_in_its_own_container_and_order() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");

    // 1. Two anonymous columns after a removed `text-motion`: the device inside
    // the first anonymous column must stay under the first column (same parent
    // as `first`), not shift into the second anonymous column (`second`).
    let two_columns = "\
use recording-device from \"nux/recording\"
use text-motion, text-range from \"nux/text\"

keyframes launch
  0s opacity=1
  3s opacity=1

component TwoColumns
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      text \"Title\" id=\"title\"
      text-motion target=\"title\" y=12 opacity=0
        text-range unit=\"word\" offset=0.5
      column
        text \"First\" id=\"first\"
        recording-device id=\"phone\" take=departure
      column
        text \"Second\" id=\"second\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/two_columns.pr", two_columns)];
    let host = compile_host(&files, &[]);
    let rec = &host.recordings[0];
    let board = DecodedRecordingBoard::of(&rec.artboard);
    let first_parent = board.element_parent(board.find_element_by_name("first")).expect("first has parent");
    let second_parent = board.element_parent(board.find_element_by_name("second")).expect("second has parent");
    assert_ne!(first_parent, second_parent, "the two anonymous columns are distinct containers");
    let phone_parent = board.element_parent(board.element_of_object(rec.tags[0].node.object).0).expect("phone has parent");
    assert_eq!(phone_parent, first_parent, "recording-device must stay under the first anonymous column, not shift into the second");

    // 2. Direct sibling order after a removed `text-motion`: `phone` written
    // before `after` must be emitted before `after` under `stage`.
    let sibling_order = "\
use recording-device from \"nux/recording\"
use text-motion, text-range from \"nux/text\"

keyframes launch
  0s opacity=1
  3s opacity=1

component SiblingOrder
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      text \"Title\" id=\"title\"
      text-motion target=\"title\" y=12 opacity=0
        text-range unit=\"word\" offset=0.5
      recording-device id=\"phone\" take=departure
      text \"After\" id=\"after\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/sibling_order.pr", sibling_order)];
    let host = compile_host(&files, &[]);
    let rec = &host.recordings[0];
    let board = DecodedRecordingBoard::of(&rec.artboard);
    let after_el = board.find_element_by_name("after");
    let (phone_el, _) = board.element_of_object(rec.tags[0].node.object);
    assert!(phone_el.0 < after_el.0, "recording-device ({phone_el:?}) must stay before `after` ({after_el:?}) in child order");
}

/// A recording tag inside a `text` paragraph, inside a paragraph run, or beneath
/// a worded `text` must be refused by the checker, never passing check and
/// faulting emit (UNIV-8240 round 2, Finding 2).
#[test]
fn a_recording_tag_inside_a_text_paragraph_or_worded_text_is_refused() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");

    // 1. Directly inside a `text` paragraph (`Held::Paragraph`).
    let in_paragraph = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component InParagraph
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      text
        text \"Title\"
        recording-camera id=\"cam\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/in_paragraph.pr", in_paragraph)];
    let Err(refused) = check_in(&files, &[], &[], "main") else {
        panic!("recording-camera inside a text paragraph must be refused at check time");
    };
    assert!(
        refused.refusals.iter().any(|r| r.id == "paragraph.holds"),
        "expected paragraph.holds refusal, got: {:#?}",
        refused.refusals
    );

    // 2. Nested inside a paragraph run (`run.holds`).
    let in_run = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component InRun
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      text
        text \"Title\"
          recording-camera id=\"cam\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/in_run.pr", in_run)];
    let Err(refused) = check_in(&files, &[], &[], "main") else {
        panic!("recording-camera inside a paragraph run must be refused at check time");
    };
    assert!(
        refused.refusals.iter().any(|r| r.id == "run.holds"),
        "expected run.holds refusal, got: {:#?}",
        refused.refusals
    );

    // 3. Beneath a worded `text` (`text.words_and_runs`).
    let in_worded_text = "\
use recording-device, recording-camera from \"nux/recording\"

keyframes launch
  0s opacity=1
  3s opacity=1

component InWordedText
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure
      text \"Title\"
        recording-camera id=\"cam\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/in_worded_text.pr", in_worded_text)];
    let Err(refused) = check_in(&files, &[], &[], "main") else {
        panic!("recording-camera beneath a worded text must be refused at check time");
    };
    assert!(
        refused.refusals.iter().any(|r| r.id == "text.words_and_runs"),
        "expected text.words_and_runs refusal, got: {:#?}",
        refused.refusals
    );
}

/// UNIV-8240 round 3 P2 #1: a recording root playing `keyframes motion1` or
/// `keyframes machine` alongside a child timed animation must not collide on
/// graph IDs (`animation.schema.duplicate_id`), while still naming the root
/// `LinearAnimation` after the author's keyframes block.
#[test]
fn recording_root_keyframes_named_motion1_or_machine_does_not_collide_with_child_animation() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    for block_name in ["motion1", "machine", "motion0"] {
        let rec = format!(
            "\
use recording-device from \"nux/recording\"

keyframes {block_name}
  0s opacity=1
  2s opacity=1

keyframes pulse
  0s opacity=1
  1s opacity=0.4

component Rec
  view
    column id=\"stage\" width=360 height=640 animation=\"{block_name}\"
      recording-device id=\"phone\" take=departure
      box id=\"badge\" width=20 height=20 animation=\"pulse 1s infinite\"
"
        );
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/rec.pr", rec.as_str())];
        let host = compile_host(&files, &[]);
        let compiled = &host.recordings[0];
        let board = DecodedRecordingBoard::of(&compiled.artboard);
        let timelines = board.linear_animations();
        let names: Vec<&str> = timelines.iter().map(|tl| tl.name.as_str()).collect();
        assert!(
            names.contains(&block_name),
            "expected recording root LinearAnimation named `{block_name}`, got {names:?}"
        );
    }
}

/// UNIV-8240 round 3 P2 #2: `recording-device` placement attributes that depend
/// on the runtime environment (`rem`, `env(safe-area-inset-*)`, or `calc(...)`
/// over them) must be refused at check time rather than silently dropped
/// during emission, while static numbers, percents, keywords, and constant
/// `calc(...)` still compile into `box_attributes` and the artboard.
#[test]
fn recording_device_refuses_environment_dependent_placement_lengths() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    for bad_attr in [
        "width=\"20rem\"",
        "top=\"env(safe-area-inset-top)\"",
        "width=\"calc(20rem + 10)\"",
        "margin=\"env(safe-area-inset-top) 16\"",
    ] {
        let rec = format!(
            "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  2s opacity=1

component BadBox
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure {bad_attr}
"
        );
        let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/bad_box.pr", rec.as_str())];
        let Err(refused) = check_in(&files, &[], &[], "main") else {
            panic!("`recording-device {bad_attr}` must be refused at check time");
        };
        assert!(
            refused.refusals.iter().any(|r| r.id == "tag.value"),
            "expected tag.value for `{bad_attr}`, got: {:#?}",
            refused.refusals
        );
    }

    // Constant `calc(100 + 20)` and static values still compile and emit cleanly.
    let good = "\
use recording-device from \"nux/recording\"

keyframes launch
  0s opacity=1
  2s opacity=1

component GoodBox
  view
    column id=\"stage\" width=360 height=640 animation=\"launch\"
      recording-device id=\"phone\" take=departure width=\"calc(100 + 20)\" height=\"50%\"
";
    let files = [("main.pr", main_with_take.as_str()), ("welcome.pr", WELCOME), ("recordings/good_box.pr", good)];
    let host = compile_host(&files, &[]);
    let dev = &host.recordings[0].tags[0];
    assert!(dev.box_attributes.iter().any(|b| b.name == "width" && b.value == RecordingBoxValue::Number(120.0)));
    assert!(dev.box_attributes.iter().any(|b| b.name == "height" && b.value == RecordingBoxValue::Percent(50.0)));
}

/// UNIV-8240 round 3 P2 #3: recording artboard emission must share the compile's
/// bounded work meter so many recordings sharing one large helper component trip
/// `limit.work` instead of multiplying work unchecked with a fresh meter each.
#[test]
fn many_recordings_sharing_a_large_helper_trip_limit_work() {
    let main_with_take = format!("{MAIN}\n{TAKE_DEPARTURE}");
    let mut big = String::from("component Big\n  view\n    column\n");
    for i in 0..600 {
        big.push_str(&format!("      box id=\"b{i}\" width=2 height=2\n"));
    }
    let mut recs = String::from("use Big from \"big\"\nuse recording-device from \"nux/recording\"\n\nkeyframes launch\n  0s opacity=1\n  1s opacity=1\n\n");
    for i in 0..400 {
        recs.push_str(&format!(
            "component Rec{i}\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"p\" take=departure\n      Big\n\n"
        ));
    }
    let files = [
        ("main.pr", main_with_take.as_str()),
        ("welcome.pr", WELCOME),
        ("big.pr", big.as_str()),
        ("recordings/many.pr", recs.as_str()),
    ];
    let checked = check_in(&files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let Err(refused) = emit_for_host(&checked, &files, &HEADER) else {
        panic!("400 recordings sharing a 600-box helper must trip limit.work under the shared meter");
    };
    assert!(refused.ran_out, "expected ran_out=true, got: {refused:#?}");
    assert!(refused.faults.is_empty(), "expected no faults, got: {:#?}", refused.faults);
    assert!(
        refused.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work refusal, got: {:#?}",
        refused.refusals
    );
}

/// A Nux recording lowers every referenced `take` into a deterministic
/// `TakeProgram` beside `CompiledRecording`, preserving `given`, `clock`,
/// `event` fields, pacing (`wait`, `hold=`, `from=`), gestures, and `expect`
/// checks, while adding zero bytes to the shipped Experience plan or scene.
#[test]
fn a_recording_lowers_its_referenced_take_program_without_adding_bytes_to_shipped_plan() {
    use primer_plan::take::{TakeAction, TakeTyped};

    let main_src = "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string)

component App
  state chosen = \"\"
  state note = \"\"

  on signed_up
    start

  action start(plan: string)
    chosen = plan
    nav = push(nav, path(\"welcome\"))

  action renote(value: string)
    note = value

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(note=note, renote=renote, close=close)  presentation=\"cover\"
";
    let welcome_src = "\
component Welcome
  props
    note: string
    renote: action(string)
    close: action

  view
    column id=\"welcome_root\" padding=24 gap=12
      text \"Welcome\" id=\"title\"
      input id=\"name_field\" value=note change=renote label=\"Name\"
      button id=\"close\" press=close
        text \"Begin\"
";
    let recording_src = "\
use recording-device, recording-camera, recording-export from \"nux/recording\"

take launch_demo
  clock to 09:30
  event signed_up plan=\"pro\"
  wait 250ms
  type \"name_field\" \"Ada\"
  tap \"close\"  hold=120ms  from=0.25 0.75
  expect ended

keyframes timeline work-end=4s
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    4s  time=4s
  \"camera\"
    1s  target=none  animation-timing-function=\"ease-in-out\"
    2s  target=\"title\"

component Launch
  view
    column width=360 height=640 animation=\"timeline\"
      recording-device id=\"phone\" take=launch_demo
      recording-camera id=\"camera\"
      recording-export fps=60
";
    let without_rec = compile_host(&[("main.pr", main_src), ("welcome.pr", welcome_src)], &[]);
    let with_rec = compile_host(
        &[("main.pr", main_src), ("welcome.pr", welcome_src), ("recordings/launch.pr", recording_src)],
        &[],
    );

    // Zero bytes added to the shipped plan or scene.
    let plan_without = primer_plan::encode_plan(without_rec.plan.tables()).expect("encode without recording");
    let plan_with = primer_plan::encode_plan(with_rec.plan.tables()).expect("encode with recording");
    assert_eq!(plan_with, plan_without, "recording + take must add zero bytes to the shipped plan");
    assert_eq!(with_rec.scene.file, without_rec.scene.file, "recording + take must add zero bytes to the shipped scene");

    assert_eq!(with_rec.recordings.len(), 1);
    let rec = &with_rec.recordings[0];
    assert_eq!(rec.takes.len(), 1);
    let take = rec.take("launch_demo").expect("referenced take is lowered");
    assert_eq!(take.name, "launch_demo");
    assert!(take.duration_ms > 0);
    assert!(matches!(take.steps[0].action, TakeAction::ClockTo(34_200_000)));
    assert!(matches!(&take.steps[1].action, TakeAction::Event { name, .. } if name == "signed_up"));
    assert!(matches!(take.steps[2].action, TakeAction::Wait(250)));
    assert_eq!(take.steps[2].timing.start_ms, 0);
    assert_eq!(take.steps[2].timing.active_ms, 250);
    assert!(matches!(&take.steps[3].action, TakeAction::Type { id, typed: TakeTyped::Text(t) } if id == "name_field" && t == "Ada"));
    assert!(matches!(&take.steps[4].action, TakeAction::Tap { id } if id == "close"));
    assert_eq!(take.steps[4].timing.active_ms, 120);
    assert_eq!(take.steps[4].timing.from, Some((0.25, 0.75)));
    assert!(matches!(take.steps[5].action, TakeAction::ExpectEnded));

    // Compiler-free NuxRecording carries the standalone command-view plan and lowered takes (zero `.riv` bytes).
    let nux_rec = rec.to_nux_recording();
    assert_eq!(nux_rec.component, "Launch");
    assert!(nux_rec.artboard_plan.starts_with(&primer_plan::bytes::PLAN_MAGIC));
    assert_eq!(nux_rec.take("launch_demo"), Some(take));
    let encoded = primer_plan::recording::encode(&nux_rec, &with_rec.names, &with_rec.plan).expect("encode .nuxrec");
    let (decoded, decoded_names) = primer_plan::recording::decode(&encoded, &with_rec.plan).expect("decode .nuxrec");
    assert_eq!(decoded, nux_rec);
    assert_eq!(decoded_names, with_rec.names);
}

/// P1 #2 (UNIV-8281): cloning large take payloads across many recording
/// components must charge the shared work meter proportionally to payload size
/// so `limit.work` trips cleanly before unbounded allocation.
#[test]
fn many_recordings_sharing_a_large_take_payload_trip_limit_work() {
    let main_src = "\
routes nav
  home \"/\"

event client signed_up(bio: string)

component App
  state text_seen = \"\"

  on signed_up
    start

  action start(bio: string)
    text_seen = bio
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  view
    column
      text \"Home\"
";
    let payload = "x".repeat(2_000);
    let mut recs = String::from("use recording-device from \"nux/recording\"\n\ntake big_take\n");
    for _ in 0..25 {
        recs.push_str(&format!("  event signed_up bio=\"{payload}\"\n"));
    }
    recs.push_str("\nkeyframes launch\n  0s opacity=1\n  1s opacity=1\n\n");
    for i in 0..400 {
        recs.push_str(&format!(
            "component Rec{i}\n  view\n    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=big_take\n\n"
        ));
    }
    let files = [("main.pr", main_src), ("recordings/many.pr", recs.as_str())];
    let checked = check_in(&files, &[], &[], "main").unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let Err(refused) = emit_for_host(&checked, &files, &HEADER) else {
        panic!("400 recordings cloning a 50 KiB take payload must trip limit.work under the shared meter");
    };
    assert!(refused.ran_out, "expected ran_out=true, got: {refused:#?}");
    assert!(refused.faults.is_empty(), "expected no faults, got: {:#?}", refused.faults);
    assert!(
        refused.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work refusal, got: {:#?}",
        refused.refusals
    );
}

/// P2 #10 (UNIV-8281): `on <device>` switches in a take lower to explicit
/// `TakeAction::OnDevice { device }` actions instead of no-op `ExpectMachineOnly`.
#[test]
fn multi_device_take_lowers_on_device_step_explicitly() {
    use primer_plan::take::TakeAction;

    let main_src = "\
routes nav
  home \"/\"

event client go()

component App
  on go
    start

  action start
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  view
    column
      text \"Home\"
";
    let rec_src = "\
use recording-device from \"nux/recording\"

take two_phones
  on phone_a
  event go
  on phone_b
  event go

keyframes launch
  0s opacity=1
  1s opacity=1

component Rec
  view
    column width=360 height=640 animation=\"launch\"\n      recording-device id=\"phone\" take=two_phones
";
    let files = [("main.pr", main_src), ("recordings/rec.pr", rec_src)];
    let host = compile_host(&files, &[]);
    let take = host.recordings[0].take("two_phones").expect("two_phones lowered");
    let devices: Vec<u8> = take
        .steps
        .iter()
        .filter_map(|step| match step.action {
            TakeAction::OnDevice { device } => Some(device),
            _ => None,
        })
        .collect();
    assert_eq!(devices, vec![0, 1], "on phone_a / on phone_b must lower to distinct OnDevice steps");
}
