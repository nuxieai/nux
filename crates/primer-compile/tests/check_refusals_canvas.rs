//! Canvas (`use canvas from "nux/graphics"`) checking, refusals (including
//! Levi D20 unknown-input diagnostics naming declared script inputs), and
//! scene/command lowering across every valid view placement.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use primer_compile::{
    Asset, AssetKind, Header, check_in, compile_with_scene_components_in_file, compile_with_scene_in,
};
use primer_plan::SceneAsset;
use rive_compiler_core::{
    DecodedRuntimePropertyValue, decode_riv_file, property_symbol_for_key, type_symbol_for_key,
};

const HEADER: Header<'static> = Header { app: "app", experience: "canvas-test", version: 1 };

const VALID_SCRIPT: &str = "\
type Inputs = {
  speed: Input<number>,
  active: Input<boolean>,
  label_text: Input<string>,
  tint: Input<Color>,
  burst: Input<Trigger>,
}

local function init(self: Inputs, context: Context): boolean
  local _a = context:shader(\"shaders/tint.wgsl\")
  local _b = context:shader(\"shaders/glow.wgsl\")
  return true
end

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    speed = 1,
    active = false,
    label_text = \"\",
    tint = 0xffffffff,
    init = init,
    draw = draw,
  }
end
";

const SHADERS: &[Asset<'static>] = &[
    Asset { path: "shaders/tint.wgsl", kind: AssetKind::Shader, bytes: 128 },
    Asset { path: "shaders/glow.wgsl", kind: AssetKind::Shader, bytes: 256 },
    Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 100, height: 100 }, bytes: 512 },
    Asset { path: "assets/reel.mp4", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 4096 },
];

fn shell(body: &str, extra: &str) -> String {
    format!(
        "\
use canvas from \"nux/graphics\"

theme
  accent = \"light-dark(#2288cc, #cc8822)\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

{extra}

component Home
  props
    close: action
  state speed = 0.6
  state active = true
  state text_val = \"hi\"
  state pulse = 0
  state maybe: option<number> = some(1)
  state show = true
  state items = [1, 2]
  view
    column
{body}
"
    )
}

#[test]
fn missing_graphics_use_offers_auto_fix() {
    let main = "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      canvas \"scripts/aurora.luau\" width=200 height=120
";
    let err = check_in(&[("main.pr", main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("unimported canvas must be refused");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "use.missing");
    let edit = err.refusals[0].write.as_ref().expect("auto-fix edit");
    assert!(edit.text.contains("use canvas from \"nux/graphics\""), "edit: {:?}", edit.text);
}

#[test]
fn canvas_source_and_children_refusals() {
    for (label, line) in [
        ("missing script", "      canvas width=200 height=120"),
        ("dynamic variable", "      canvas text_val width=200 height=120"),
        ("template path", "      canvas `scripts/${text_val}.luau` width=200 height=120"),
        ("script attribute", "      canvas script=\"scripts/aurora.luau\" width=200 height=120"),
    ] {
        let main = shell(line, "");
        let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
            .expect_err(label);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.source"], "{label}: {err:#?}");
    }

    let with_child = shell("      canvas \"scripts/aurora.luau\" width=200 height=120\n        text \"Over\"", "");
    let err = check_in(&[("main.pr", &with_child), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("canvas with children");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.children"], "{err:#?}");
}

#[test]
fn canvas_script_kind_and_input_name_refusals_point_at_script_line() {
    let main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120", "");

    // Non-Node protocol
    let layout_script = "type Inputs = {}\nreturn function(): Layout<Inputs>\n  return {}\nend\n";
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", layout_script)], SHADERS, &[], "main")
        .expect_err("Layout protocol");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "canvas.script_kind");
    assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    assert_eq!(err.refusals[0].at.start.line, 2);

    // Unsupported input kinds (Artboard points to Nux's Component name; Vec2 refused cleanly)
    for (input_ty, expected_fragment) in [
        ("Artboard", "Input<Component>"),
        ("Vec2", "Input<Vec2>"),
    ] {
        let bad_input_script = format!("type Inputs = {{\n  item: Input<{input_ty}>,\n}}\nreturn function(): Node<Inputs>\n  return {{}}\nend\n");
        let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", &bad_input_script)], SHADERS, &[], "main")
            .expect_err("unsupported input");
        assert_eq!(err.refusals.len(), 1, "{input_ty}: {err:#?}");
        assert_eq!(err.refusals[0].id, "canvas.script_kind", "{input_ty}");
        assert_eq!(err.refusals[0].file, "scripts/aurora.luau", "{input_ty}");
        assert_eq!(err.refusals[0].at.start.line, 2, "{input_ty}");
        assert!(
            err.refusals[0].message.contains(expected_fragment),
            "{input_ty}: expected `{expected_fragment}` in `{}`",
            err.refusals[0].message
        );
    }

    // Reserved canvas attribute collision
    let reserved_script = "type Inputs = {\n  opacity: Input<number>,\n}\nreturn function(): Node<Inputs>\n  return {}\nend\n";
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", reserved_script)], SHADERS, &[], "main")
        .expect_err("reserved input name");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "canvas.input_name");
    assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    assert_eq!(err.refusals[0].at.start.line, 2);

    // Duplicate input name
    let dup_script = "type Inputs = {\n  speed: Input<number>,\n  speed: Input<number>,\n}\nreturn function(): Node<Inputs>\n  return {}\nend\n";
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", dup_script)], SHADERS, &[], "main")
        .expect_err("duplicate input name");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "canvas.input_name");
    assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    assert_eq!(err.refusals[0].at.start.line, 3);
    assert_eq!(err.refusals[0].also.len(), 1);
    assert_eq!(err.refusals[0].also[0].at.start.line, 2);
}

#[test]
fn d20_unknown_or_mistyped_canvas_input_names_declared_inputs() {
    // Near-spelling typo: offers edit + lists declared inputs
    let typo_main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120 sped=0.5", "");
    let err = check_in(&[("main.pr", &typo_main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("mistyped input");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    let r = &err.refusals[0];
    assert_eq!(r.id, "canvas.unknown_input");
    assert!(r.fix.contains("`speed`") && r.fix.contains("`tint`") && r.fix.contains("`burst`"), "fix: {}", r.fix);
    assert_eq!(r.write.as_ref().map(|e| e.text.as_str()), Some("speed"));

    // Completely unknown input: lists declared inputs
    let unknown_main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120 sparkle=4", "");
    let err = check_in(&[("main.pr", &unknown_main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("unknown input");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "canvas.unknown_input");
    assert!(err.refusals[0].fix.contains("`speed`"), "fix: {}", err.refusals[0].fix);

    // Script declaring no inputs
    let empty_script = "type Inputs = {}\nreturn function(): Node<Inputs>\n  return {}\nend\n";
    let no_inputs_main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120 speed=1", "");
    let err = check_in(&[("main.pr", &no_inputs_main), ("scripts/aurora.luau", empty_script)], SHADERS, &[], "main")
        .expect_err("script with no inputs");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "canvas.unknown_input");
    assert!(err.refusals[0].message.contains("declares no inputs"), "msg: {}", err.refusals[0].message);

    // Non-reserved input that happens to be a foreign attribute word (e.g. `size`)
    let size_script = "type Inputs = {\n  size: Input<number>,\n}\nreturn function(): Node<Inputs>\n  return { size = 10 }\nend\n";
    let size_main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120 size=42", "");
    check_in(&[("main.pr", &size_main), ("scripts/aurora.luau", size_script)], SHADERS, &[], "main")
        .expect("declared input `size` must not be intercepted by foreign attributes");
}

#[test]
fn canvas_input_value_type_checking() {
    for (label, attr) in [
        ("number gets string", "speed=\"fast\""),
        ("boolean gets number", "active=1"),
        ("string gets number", "label_text=42"),
        ("trigger gets boolean", "burst=true"),
    ] {
        let main = shell(&format!("      canvas \"scripts/aurora.luau\" width=200 height=120 {attr}"), "");
        let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
            .expect_err(label);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{label}: {err:#?}");
    }
}

#[test]
fn canvas_shader_path_and_missing_files_refused_on_script_line() {
    let main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120", "");

    // Computed shader path (variable, concat, interpolated)
    for (label, call) in [
        ("variable", "local p = \"shaders/tint.wgsl\"\n  local _s = context:shader(p)"),
        ("concat", "local _s = context:shader(\"shaders/\" .. \"tint.wgsl\")"),
        ("interpolated", "local k = \"tint\"\n  local _s = context:shader(`shaders/{k}.wgsl`)"),
    ] {
        let script = format!("type Inputs = {{}}\nlocal function init(self: Inputs, context: Context): boolean\n  {call}\n  return true\nend\nreturn function(): Node<Inputs>\n  return {{ init = init }}\nend\n");
        let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", &script)], SHADERS, &[], "main")
            .expect_err(label);
        assert_eq!(err.refusals.len(), 1, "{label}: {err:#?}");
        assert_eq!(err.refusals[0].id, "canvas.shader_path");
        assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    }

    // Missing shader file -> asset.missing on script's line
    let missing_shader = "type Inputs = {}\nlocal function init(self: Inputs, context: Context): boolean\n  local _s = context:shader(\"shaders/tnt.wgsl\")\n  return true\nend\nreturn function(): Node<Inputs>\n  return { init = init }\nend\n";
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", missing_shader)], SHADERS, &[], "main")
        .expect_err("missing shader");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "asset.missing");
    assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    assert_eq!(err.refusals[0].at.start.line, 3);

    // Wrong file kind for shader (PNG passed to context:shader)
    let png_shader = "type Inputs = {}\nlocal function init(self: Inputs, context: Context): boolean\n  local _s = context:shader(\"assets/hero.png\")\n  return true\nend\nreturn function(): Node<Inputs>\n  return { init = init }\nend\n";
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", png_shader)], SHADERS, &[], "main")
        .expect_err("wrong shader kind");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "asset.kind");
    assert_eq!(err.refusals[0].file, "scripts/aurora.luau");
    assert_eq!(err.refusals[0].at.start.line, 3);

    // Missing script file -> asset.missing on main.pr line with near-path edit
    let missing_script_main = shell("      canvas \"scripts/arora.luau\" width=200 height=120", "");
    let err = check_in(&[("main.pr", &missing_script_main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("missing script");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "asset.missing");
    assert_eq!(err.refusals[0].file, "main");
    assert_eq!(err.refusals[0].write.as_ref().map(|e| e.text.as_str()), Some("\"scripts/aurora.luau\""));

    // Wrong kind for script (PNG passed to canvas)
    let png_script_main = shell("      canvas \"assets/hero.png\" width=200 height=120", "");
    let err = check_in(&[("main.pr", &png_script_main), ("scripts/aurora.luau", VALID_SCRIPT)], SHADERS, &[], "main")
        .expect_err("wrong script kind");
    assert_eq!(err.refusals.len(), 1, "{err:#?}");
    assert_eq!(err.refusals[0].id, "asset.kind");
}

#[test]
fn canvas_lowers_to_scripted_drawable_and_inputs_on_both_routes_and_all_placements() {
    let extra = "\
component Tile
  props
    n: number
    pulse: number
  view
    canvas \"scripts/aurora.luau\" width=80 height=80 speed=n active=true label_text=\"tile\" tint=#112233 burst=pulse
";
    let body = "      canvas \"scripts/aurora.luau\" id=\"hero\" width=320 height=180 speed=speed active=active label_text=text_val tint=\"accent\" burst=pulse
      stack width=100 height=100
        canvas \"scripts/aurora.luau\" width=100 height=100 speed=2.5 active=false label_text=\"fixed\" tint=#ff00aa burst=0
        text \"Overlay\"
      if show
        canvas \"scripts/aurora.luau\" id=\"cond\" width=120 height=60 speed=speed
      else
        text \"Hidden\"
      match maybe
        case some(v)
          canvas \"scripts/aurora.luau\" width=60 height=60 speed=v
        case none
          text \"Other\"
      Tile(n=speed, pulse=pulse)
      for item in items key=item
        Tile(n=item, pulse=pulse)";
    let main = shell(body, extra);
    let files = [("main.pr", main.as_str()), ("scripts/aurora.luau", VALID_SCRIPT)];

    // Scene-file route
    let (_, _, scene) = compile_with_scene_components_in_file(&files, SHADERS, &[], "main", &HEADER)
        .expect("scene-file route compiles cleanly");
    let shader_positions: Vec<usize> = scene
        .assets
        .iter()
        .enumerate()
        .filter_map(|(i, a)| matches!(a, SceneAsset::Shader { .. }).then_some(i))
        .collect();
    let script_positions: Vec<usize> = scene
        .assets
        .iter()
        .enumerate()
        .filter_map(|(i, a)| matches!(a, SceneAsset::Script { .. }).then_some(i))
        .collect();
    assert_eq!(shader_positions.len(), 2, "both shaders listed: {:?}", scene.assets);
    assert_eq!(script_positions.len(), 1, "script listed once: {:?}", scene.assets);
    assert!(
        shader_positions.iter().all(|&s| s < script_positions[0]),
        "shaders must be listed before scripts: {:?}",
        scene.assets
    );

    let decoded = decode_riv_file(&scene.file, &BTreeMap::new()).expect("scene decodes cleanly");
    let has_type = |name: &str| {
        decoded.objects.iter().any(|r| type_symbol_for_key(r.type_key).as_deref() == Some(name))
    };
    assert!(has_type("ShaderAssetBase"));
    assert!(has_type("ScriptAssetBase"));
    assert!(has_type("ScriptedDrawableBase"));
    assert!(has_type("ScriptInputNumberBase"));
    assert!(has_type("ScriptInputBooleanBase"));
    assert!(has_type("ScriptInputStringBase"));
    assert!(has_type("ScriptInputColorBase"));
    assert!(has_type("ScriptInputTriggerBase"));

    // Verify fixed canvas input record wrote constant number 2.5
    let has_fixed_speed = decoded.objects.iter().any(|r| {
        type_symbol_for_key(r.type_key).as_deref() == Some("ScriptInputNumberBase")
            && r.properties.iter().any(|p| {
                property_symbol_for_key(p.key).as_deref()
                    == Some("CustomPropertyNumberBase::propertyValuePropertyKey")
                    && p.value == DecodedRuntimePropertyValue::Double(2.5)
            })
    });
    assert!(has_fixed_speed, "fixed canvas input must write propertyValue constant");

    // Command-made route
    let (made_plan, _, made_scene) = compile_with_scene_in(&files, SHADERS, &[], "main", &HEADER)
        .expect("command-made route compiles cleanly without SceneFileGate");
    assert!(made_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for canvas Script/Shader views");
    assert!(made_scene.assets.contains(&SceneAsset::Shader { path: "shaders/tint.wgsl".to_owned() }));
    assert!(made_scene.assets.contains(&SceneAsset::Shader { path: "shaders/glow.wgsl".to_owned() }));
    assert!(made_scene.assets.contains(&SceneAsset::Script { path: "scripts/aurora.luau".to_owned() }));
    // Command-made plan must contain Create rows for ScriptedDrawable + ScriptInput* objects
    assert!(
        made_plan
            .tables()
            .element_objects
            .iter()
            .any(|o| type_symbol_for_key(o.kind).as_deref() == Some("ScriptedDrawableBase")),
        "command-made plan must create ScriptedDrawableBase by command"
    );
    assert!(
        made_plan
            .tables()
            .element_objects
            .iter()
            .any(|o| type_symbol_for_key(o.kind).as_deref() == Some("ScriptInputTriggerBase")),
        "command-made plan must create ScriptInputTriggerBase by command"
    );
}

#[test]
fn canvas_image_and_video_inputs_check_and_lower_on_both_routes() {
    let media_script = "\
type Inputs = {
  art: Input<Image>,
  clip: Input<Video>,
}

local function draw(self: Inputs, renderer: Renderer)
end

return function(): Node<Inputs>
  return {
    draw = draw,
  }
end
";
    // Non-quoted values for Input<Image> / Input<Video> -> canvas.input_value
    for (label, attr) in [
        ("image gets number", "art=42"),
        ("image gets state string", "art=text_val"),
        ("video gets number", "clip=42"),
        ("video gets state string", "clip=text_val"),
    ] {
        let main = shell(&format!("      canvas \"scripts/media.luau\" width=200 height=120 {attr}"), "");
        let err = check_in(&[("main.pr", &main), ("scripts/media.luau", media_script)], SHADERS, &[], "main")
            .expect_err(label);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{label}: {err:#?}");
    }

    // Wrong asset kinds -> asset.kind
    for (label, attr) in [
        ("video passed to Input<Image>", "art=\"assets/reel.mp4\""),
        ("shader passed to Input<Image>", "art=\"shaders/tint.wgsl\""),
        ("picture passed to Input<Video>", "clip=\"assets/hero.png\""),
        ("shader passed to Input<Video>", "clip=\"shaders/tint.wgsl\""),
    ] {
        let main = shell(&format!("      canvas \"scripts/media.luau\" width=200 height=120 {attr}"), "");
        let err = check_in(&[("main.pr", &main), ("scripts/media.luau", media_script)], SHADERS, &[], "main")
            .expect_err(label);
        assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["asset.kind"], "{label}: {err:#?}");
    }

    // Missing picture / video files -> asset.missing with near-path edit
    let typo_img = shell("      canvas \"scripts/media.luau\" width=200 height=120 art=\"assets/her.png\"", "");
    let err = check_in(&[("main.pr", &typo_img), ("scripts/media.luau", media_script)], SHADERS, &[], "main")
        .expect_err("missing picture");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["asset.missing"]);
    assert_eq!(err.refusals[0].write.as_ref().map(|e| e.text.as_str()), Some("\"assets/hero.png\""));

    let typo_vid = shell("      canvas \"scripts/media.luau\" width=200 height=120 clip=\"assets/rel.mp4\"", "");
    let err = check_in(&[("main.pr", &typo_vid), ("scripts/media.luau", media_script)], SHADERS, &[], "main")
        .expect_err("missing video");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["asset.missing"]);
    assert_eq!(err.refusals[0].write.as_ref().map(|e| e.text.as_str()), Some("\"assets/reel.mp4\""));

    // Valid Input<Image> + Input<Video> lower cleanly on both scene-file and command-built routes.
    let valid_main = shell(
        "      canvas \"scripts/media.luau\" id=\"stage\" width=240 height=160 art=\"assets/hero.png\" clip=\"assets/reel.mp4\"",
        "",
    );
    let files = [("main.pr", valid_main.as_str()), ("scripts/media.luau", media_script)];

    // Scene-file route
    let (_, _, file_scene) = compile_with_scene_components_in_file(&files, SHADERS, &[], "main", &HEADER)
        .expect("scene-file route compiles cleanly");
    let pic_pos = file_scene
        .assets
        .iter()
        .position(|a| matches!(a, SceneAsset::Picture { path, .. } if path == "assets/hero.png"))
        .expect("picture asset listed");
    let vid_pos = file_scene
        .assets
        .iter()
        .position(|a| matches!(a, SceneAsset::Video { path, .. } if path == "assets/reel.mp4"))
        .expect("video asset listed");
    let script_pos = file_scene
        .assets
        .iter()
        .position(|a| matches!(a, SceneAsset::Script { path } if path == "scripts/media.luau"))
        .expect("script asset listed");
    assert!(pic_pos < script_pos && vid_pos < script_pos, "media assets must precede scripts: {:?}", file_scene.assets);

    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("scene decodes");
    let has_media_input = |type_name: &str, prop_name: &str, expected_asset_id: u32| {
        decoded.objects.iter().any(|r| {
            type_symbol_for_key(r.type_key).as_deref() == Some(type_name)
                && r.properties.iter().any(|p| {
                    property_symbol_for_key(p.key).as_deref() == Some(prop_name)
                        && p.value == DecodedRuntimePropertyValue::Uint(expected_asset_id)
                })
        })
    };
    assert!(has_media_input("ScriptInputImageBase", "ScriptInputImageBase::assetIdPropertyKey", pic_pos as u32));
    assert!(has_media_input("ScriptInputVideoBase", "ScriptInputVideoBase::assetIdPropertyKey", vid_pos as u32));

    // Command-made route
    let (made_plan, _, made_scene) = compile_with_scene_in(&files, SHADERS, &[], "main", &HEADER)
        .expect("command-made route compiles cleanly");
    assert!(made_scene.assets.contains(&SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 100, height: 100 }));
    assert!(made_scene.assets.contains(&SceneAsset::Video { path: "assets/reel.mp4".to_owned(), width: 640, height: 360 }));
    assert!(made_scene.assets.contains(&SceneAsset::Script { path: "scripts/media.luau".to_owned() }));
    assert!(
        made_plan
            .tables()
            .element_objects
            .iter()
            .any(|o| type_symbol_for_key(o.kind).as_deref() == Some("ScriptInputImageBase")),
        "command-made plan must create ScriptInputImageBase by command"
    );
    assert!(
        made_plan
            .tables()
            .element_objects
            .iter()
            .any(|o| type_symbol_for_key(o.kind).as_deref() == Some("ScriptInputVideoBase")),
        "command-made plan must create ScriptInputVideoBase by command"
    );
    let made_tables = made_plan.tables();
    assert!(
        made_tables.constants.iter().any(|c| {
            property_symbol_for_key(c.property).as_deref() == Some("ScriptInputImageBase::assetIdPropertyKey")
                && matches!(c.value, primer_plan::EngineValue::Asset(path) if made_tables.string(path) == Some("assets/hero.png"))
        }),
        "command-made plan must carry Asset(\"assets/hero.png\") constant on ScriptInputImageBase"
    );
    assert!(
        made_tables.constants.iter().any(|c| {
            property_symbol_for_key(c.property).as_deref() == Some("ScriptInputVideoBase::assetIdPropertyKey")
                && matches!(c.value, primer_plan::EngineValue::Asset(path) if made_tables.string(path) == Some("assets/reel.mp4"))
        }),
        "command-made plan must carry Asset(\"assets/reel.mp4\") constant on ScriptInputVideoBase"
    );
}

#[test]
fn canvas_component_input_compiles_both_routes_and_refuses_bad_values_and_cycles() {
    use primer_compile::{compile_with_scene_components_in_file, compile_with_scene_in};
    use rive_compiler_core::{DecodedRuntimePropertyValue, decode_riv_file, property_symbol_for_key, type_symbol_for_key};
    use std::collections::BTreeMap;

    let stage_script = "\
type Inputs = {
  card: Input<Component>,
}
local function draw(self: Inputs, renderer: Renderer) end
return function(): Node<Inputs>
  return { draw = draw }
end
";
    let card_component = "\
component Badge
  view
    box width=120 height=64 background-color=#2563eb
      text \"Pro\" color=#ffffff
";
    let good_main = format!(
        "{}\n{card_component}",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=Badge", ""),
    );
    let files = [
        ("main.pr", good_main.as_str()),
        ("scripts/stage.luau", stage_script),
    ];

    // Command-made route emits ZERO `.riv` bytes and carries `ScriptInputArtboardBase` +
    // `EngineValue::Asset("nux:component:<id>")` pointing at `Badge`'s plan ComponentId.
    let (made_plan, _, made_scene) = compile_with_scene_in(&files, SHADERS, &[], "main", &HEADER)
        .expect("Input<Component> command-made route compiles cleanly");
    assert!(made_scene.file.is_empty(), "command-made Input<Component> Experience emits zero .riv bytes");
    let made_tables = made_plan.tables();
    assert!(
        made_tables
            .element_objects
            .iter()
            .any(|o| type_symbol_for_key(o.kind).as_deref() == Some("ScriptInputArtboardBase")),
        "command-made plan must create ScriptInputArtboardBase by command"
    );
    let badge_comp_idx = made_tables
        .components
        .iter()
        .position(|c| made_tables.string(c.name) == Some("Badge"))
        .expect("Badge component emitted in plan");
    let expected_artboard_name = format!("nux:component:{badge_comp_idx}");
    assert!(
        made_tables.constants.iter().any(|c| {
            property_symbol_for_key(c.property).as_deref() == Some("ScriptInputArtboardBase::artboardIdPropertyKey")
                && matches!(c.value, primer_plan::EngineValue::Asset(name) if made_tables.string(name) == Some(expected_artboard_name.as_str()))
        }),
        "command-made plan must carry Asset(\"{expected_artboard_name}\") on ScriptInputArtboardBase"
    );

    // Scene-file route resolves `ScriptInputArtboardBase::artboardIdPropertyKey` to Badge's artboard index.
    let (file_plan, _, file_scene) = compile_with_scene_components_in_file(&files, SHADERS, &[], "main", &HEADER)
        .expect("Input<Component> scene-file route compiles cleanly");
    let file_tables = file_plan.tables();
    let file_badge_id = file_tables
        .components
        .iter()
        .position(|c| file_tables.string(c.name) == Some("Badge"))
        .map(|i| primer_plan::ComponentId(i as u32))
        .expect("Badge component emitted in file-route plan");
    let badge_artboard = file_scene
        .addresses
        .component(file_badge_id)
        .expect("Badge artboard address")
        .artboard;
    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("valid .riv bytes");
    assert!(
        decoded.objects.iter().any(|obj| {
            type_symbol_for_key(obj.type_key).as_deref() == Some("ScriptInputArtboardBase")
                && obj.properties.iter().any(|p| {
                    property_symbol_for_key(p.key).as_deref() == Some("ScriptInputArtboardBase::artboardIdPropertyKey")
                        && p.value == DecodedRuntimePropertyValue::Uint(badge_artboard)
                })
        }),
        "scene-file route must resolve ScriptInputArtboardBase::artboardIdPropertyKey to Badge artboard {badge_artboard}"
    );

    // Refusal cases: quoted name, call expression, unknown component, component with props, component with slot, root component.
    let quoted_main = format!(
        "{}\n{card_component}",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=\"Badge\"", ""),
    );
    let err = check_in(&[("main.pr", &quoted_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("quoted component name refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    let call_main = format!(
        "{}\n{card_component}",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=Badge()", ""),
    );
    let err = check_in(&[("main.pr", &call_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("component call expression refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    let unknown_main = shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=Missing", "");
    let err = check_in(&[("main.pr", &unknown_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("unknown component name refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    let with_props_main = format!(
        "{}\ncomponent NeedsProp\n  props\n    label: string\n  view\n    text label\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=NeedsProp", ""),
    );
    let err = check_in(&[("main.pr", &with_props_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("component with props refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    let with_slot_main = format!(
        "{}\ncomponent WithSlot\n  slot\n  view\n    column\n      children\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=WithSlot", ""),
    );
    let err = check_in(&[("main.pr", &with_slot_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("component with slot refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    let root_main = shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=App", "");
    let err = check_in(&[("main.pr", &root_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("root component refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");

    // Self-recursive cycle via Input<Component> is caught by `view.uses_itself`.
    let cycle_main = format!(
        "{}\ncomponent LoopCard\n  view\n    canvas \"scripts/stage.luau\" width=120 height=80 card=LoopCard\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=LoopCard", ""),
    );
    let err = check_in(&[("main.pr", &cycle_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("self-referential Input<Component> cycle refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["view.uses_itself"], "{err:#?}");

    // Animated Input<Component> targets (direct `animation=`, `transition=`, and transitive child `animation=`)
    // are refused at compile time so they never render stuck frozen at their initial frame.
    let direct_anim_main = format!(
        "{}\nkeyframes fade-in\n  from\n    opacity=0\n  to\n    opacity=1\n\ncomponent AnimatedBadge\n  view\n    box width=120 height=64 animation=\"fade-in 300ms ease-out\"\n      text \"Pro\"\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=AnimatedBadge", ""),
    );
    let err = check_in(&[("main.pr", &direct_anim_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("direct animated Input<Component> target refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");
    assert!(err.refusals[0].message.contains("animation="), "{err:#?}");

    let transition_main = format!(
        "{}\ncomponent ShiftingBadge\n  state hot = false\n  view\n    box width=120 height=64 opacity=(hot ? 1 : 0.5) transition=\"opacity 200ms ease-out\"\n      text \"Pro\"\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=ShiftingBadge", ""),
    );
    let err = check_in(&[("main.pr", &transition_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("transitioned Input<Component> target refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");
    assert!(err.refusals[0].message.contains("transition="), "{err:#?}");

    let nested_anim_main = format!(
        "{}\nkeyframes pulse\n  from\n    opacity=0.2\n  to\n    opacity=1\n\ncomponent InnerPulse\n  view\n    box width=40 height=40 animation=\"pulse 400ms ease-in-out\"\n\ncomponent OuterCard\n  view\n    column width=120 height=64\n      InnerPulse\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=OuterCard", ""),
    );
    let err = check_in(&[("main.pr", &nested_anim_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("transitively animated Input<Component> target refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");
    assert!(err.refusals[0].message.contains("animation="), "{err:#?}");

    // Animated box inside an inline `for` body within the Input<Component> target is refused.
    let inline_for_target_main = format!(
        "{}\nkeyframes pulse\n  from\n    opacity=0.2\n  to\n    opacity=1\n\ncomponent InlineForCard\n  state items = [1]\n  view\n    column width=120 height=64\n      for n in items key=n\n        box width=40 height=40 animation=\"pulse 400ms ease-in-out\"\n",
        shell("      canvas \"scripts/stage.luau\" width=240 height=160 card=InlineForCard", ""),
    );
    let err = check_in(&[("main.pr", &inline_for_target_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("Input<Component> target with animated box inside inline for refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");
    assert!(err.refusals[0].message.contains("animation="), "{err:#?}");

    // Canvas placed inside an inline `for` body referencing an animated Input<Component> target is refused.
    let canvas_in_inline_for_main = format!(
        "{}\nkeyframes pulse\n  from\n    opacity=0.2\n  to\n    opacity=1\n\ncomponent AnimatedItem\n  view\n    box width=40 height=40 animation=\"pulse 400ms ease-in-out\"\n",
        shell(
            "      for n in [1] key=n\n        canvas \"scripts/stage.luau\" width=120 height=80 card=AnimatedItem",
            "",
        ),
    );
    let err = check_in(&[("main.pr", &canvas_in_inline_for_main), ("scripts/stage.luau", stage_script)], SHADERS, &[], "main")
        .expect_err("canvas inside inline for referencing animated Input<Component> refused");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.input_value"], "{err:#?}");
    assert!(err.refusals[0].message.contains("animation="), "{err:#?}");
}

#[test]
fn canvas_luau_reader_handles_nested_helpers_escapes_backticks_and_shader_methods() {
    let main = shell("      canvas \"scripts/aurora.luau\" width=200 height=120 speed=1.5", "");

    // Nested helper returning Node<{}> before a module-level Layout<{}> must be refused.
    let nested_helper_layout = r#"
local function makeHelper()
    return function(): Node<{ speed: Input<number> }>
        return { speed = 1, draw = function(self, r) end }
    end
end
return function(): Layout<{}>
    return {}
end
"#;
    let err = check_in(&[("main.pr", &main), ("scripts/aurora.luau", nested_helper_layout)], SHADERS, &[], "main")
        .expect_err("module-level Layout must be refused even after a nested Node helper");
    assert_eq!(err.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.script_kind"]);

    // Valid script with hex-escaped shader path, backtick interpolation with quoted brace,
    // and helper method named `:shader` must compile cleanly.
    let fancy_script = "type Inputs = { speed: Input<number> }\nlocal Helper = {}\nfunction Helper:shader(path)\n    return path\nend\nlocal s = `{string.format(\"{\")}`\nreturn function(context): Node<Inputs>\n    local sh = context:shader(\"shaders/\\x74int.wgsl\")\n    return { speed = 1, s = s, sh = sh, draw = function(self, r) end }\nend\n";
    let (_, _, scene) = compile_with_scene_in(
        &[("main.pr", &main), ("scripts/aurora.luau", fancy_script)],
        SHADERS,
        &[],
        "main",
        &HEADER,
    )
    .expect("valid Luau escapes, backtick quoted braces, and :shader method declaration compile cleanly");
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/tint.wgsl".to_owned() }));
}

#[test]
fn many_canvas_elements_share_one_shader_list_allocation() {
    use primer_compile::checked::ViewNode;
    use std::sync::Arc;

    let shader_paths: Vec<String> = (0..40).map(|i| format!("shaders/s{i}.wgsl")).collect();
    let shader_assets: Vec<Asset<'_>> = shader_paths
        .iter()
        .map(|path| Asset { path: path.as_str(), kind: AssetKind::Shader, bytes: 64 })
        .collect();
    let mut script = String::from("type Inputs = {}\nreturn function(context): Node<Inputs>\n");
    for path in &shader_paths {
        script.push_str(&format!("  local _s = context:shader(\"{path}\")\n"));
    }
    script.push_str("  return { draw = function(self, r) end }\nend\n");

    let mut body = String::new();
    for _ in 0..40 {
        body.push_str("      canvas \"scripts/many.luau\" width=20 height=20\n");
    }
    let main = shell(body.trim_end(), "");
    let checked = check_in(
        &[("main.pr", &main), ("scripts/many.luau", &script)],
        &shader_assets,
        &[],
        "main",
    )
    .expect("40 canvas elements sharing one script with 40 shaders must check cleanly");

    let home = checked
        .components
        .iter()
        .find(|component| component.name.text == "Home")
        .expect("Home component");
    let mut shader_arcs: Vec<&Arc<[String]>> = Vec::new();
    fn collect<'a>(node: &'a ViewNode, out: &mut Vec<&'a Arc<[String]>>) {
        match node {
            ViewNode::Element(el) => {
                if let Some(canvas) = &el.canvas {
                    out.push(&canvas.shaders);
                }
                for child in &el.children {
                    collect(child, out);
                }
            }
            ViewNode::If { then, otherwise, .. } => {
                collect(then, out);
                if let Some(other) = otherwise {
                    collect(other, out);
                }
            }
            ViewNode::Match { cases, .. } => {
                for case in cases {
                    collect(&case.shows, out);
                }
            }
            ViewNode::Use(_) | ViewNode::For(_) | ViewNode::Children { .. } => {}
        }
    }
    for node in &home.view {
        collect(node, &mut shader_arcs);
    }
    assert_eq!(shader_arcs.len(), 40);
    assert_eq!(shader_arcs[0].len(), 40);
    for arc in &shader_arcs[1..] {
        assert!(
            Arc::ptr_eq(shader_arcs[0], arc),
            "every canvas referencing the same script must share one Arc<[String]> allocation"
        );
    }
}
