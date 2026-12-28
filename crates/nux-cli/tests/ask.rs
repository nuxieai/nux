use std::ffi::OsString;
use std::fs;

use nux_cli::{CLEAN, REFUSED, WRONG, run};

fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn minimal_glb_with_material_and_animation() -> Vec<u8> {
    // 3 vertices (36 bytes) + 2 keyframe times (8 bytes) + 2 vec3 translations (24 bytes) = 68 bytes.
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 2.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    for f in [0.0f32, 1.5] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    for f in [0.0f32, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":8}},{{"buffer":0,"byteOffset":44,"byteLength":24}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[2,2,0]}},{{"bufferView":1,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1.5]}},{{"bufferView":2,"componentType":5126,"count":2,"type":"VEC3"}}],"materials":[{{"name":"GoldTrim","pbrMetallicRoughness":{{"baseColorFactor":[1.0,0.8,0.2,1.0],"metallicFactor":0.9,"roughnessFactor":0.25}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"name":"Trophy","mesh":0}}],"animations":[{{"name":"Float","channels":[{{"sampler":0,"target":{{"node":0,"path":"translation"}}}}],"samplers":[{{"input":1,"output":2,"interpolation":"LINEAR"}}]}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

#[test]
fn primer_ask_inspects_wgsl_shader_in_json_and_text() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-wgsl-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    let wgsl_path = dir.join("aurora.wgsl");
    fs::write(
        &wgsl_path,
        r#"
@group(1) @binding(1) var art: texture_2d<f32>;

struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// color default=#2288cc
    tint: vec4<f32>,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(art, art_sampler, in.uv) * input.tint;
}
"#,
    )
    .expect("write wgsl");

    let path_str = wgsl_path.to_string_lossy().into_owned();
    let mut json_out = Vec::new();
    let code = run(&os(&["ask", &path_str, "--json"]), &mut json_out);
    assert_eq!(code, CLEAN);
    let json_text = String::from_utf8(json_out).expect("utf8");
    assert!(json_text.contains("\"name\":\"speed\""));
    assert!(json_text.contains("\"kind\":\"f32\""));
    assert!(json_text.contains("\"range\":[0,3]"));
    assert!(json_text.contains("\"name\":\"tint\""));
    assert!(json_text.contains("\"kind\":\"color\""));
    assert!(json_text.contains("\"textures\":[{\"name\":\"art\",\"binding\":1"));

    let mut plain_out = Vec::new();
    let code2 = run(&os(&["ask", &path_str]), &mut plain_out);
    assert_eq!(code2, CLEAN);
    let plain_text = String::from_utf8(plain_out).expect("utf8");
    assert!(plain_text.contains("speed: f32 range=0..3"));
    assert!(plain_text.contains("tint: color"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_refuses_bad_wgsl_and_inventories_experience_folder() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-folder-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("shaders")).expect("mkdir shaders");
    fs::create_dir_all(dir.join("models")).expect("mkdir models");
    fs::write(
        dir.join("main.pr"),
        "event client opened()\ncomponent App\n  view\n    column id=\"hero\"\n      text \"Hi\"\n",
    )
    .expect("write pr");
    fs::write(
        dir.join("models/trophy.glb"),
        minimal_glb_with_material_and_animation(),
    )
    .expect("write glb");
    fs::write(
        dir.join("shaders/foil.wgsl"),
        r#"
struct Inputs {
    /// default=1.0 range=0..2
    shimmer: f32,
}
fn paint(c: NuxPaint) -> vec4<f32> {
    return vec4<f32>(1.0);
}
"#,
    )
    .expect("write foil");

    let dir_str = dir.to_string_lossy().into_owned();
    let mut out = Vec::new();
    let code = run(&os(&["ask", &dir_str, "--json"]), &mut out);
    assert_eq!(code, CLEAN);
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.contains("\"sources\":[\"main.pr\"]"));
    assert!(text.contains("\"components\":[\"App\"]"));
    assert!(text.contains("\"events\":[\"opened\"]"));
    assert!(text.contains("\"elementIds\":[\"hero\"]"));
    assert!(text.contains("\"path\":\"models/trophy.glb\""));
    assert!(text.contains("\"triangles\":1"));
    assert!(text.contains("\"name\":\"GoldTrim\""));
    assert!(text.contains("\"name\":\"Float\""));
    assert!(text.contains("\"paint\":true"));
    assert!(text.contains("\"name\":\"shimmer\""));

    // Add a broken shader -> `nux ask` returns REFUSED with problem detail.
    fs::write(
        dir.join("shaders/broken.wgsl"),
        "struct Inputs {\n    /// color\n    bad: f32,\n}\n",
    )
    .expect("write broken");
    let mut bad_out = Vec::new();
    let bad_code = run(&os(&["ask", &dir_str, "--json"]), &mut bad_out);
    assert_eq!(bad_code, REFUSED);
    let bad_text = String::from_utf8(bad_out).expect("utf8");
    assert!(bad_text.contains("requires `vec4<f32>`"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_inspects_glb_3d_model_in_json_and_text_and_refuses_corrupt_glb() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-glb-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    let glb_path = dir.join("trophy.glb");
    fs::write(&glb_path, minimal_glb_with_material_and_animation()).expect("write glb");

    let path_str = glb_path.to_string_lossy().into_owned();
    let mut json_out = Vec::new();
    let code = run(&os(&["ask", &path_str, "--json"]), &mut json_out);
    assert_eq!(code, CLEAN);
    let json_text = String::from_utf8(json_out).expect("utf8");
    assert!(json_text.contains("\"meshes\":1"));
    assert!(json_text.contains("\"vertices\":3"));
    assert!(json_text.contains("\"triangles\":1"));
    assert!(json_text.contains("\"name\":\"GoldTrim\""));
    assert!(json_text.contains("\"metallic\":0.9"));
    assert!(json_text.contains("\"name\":\"Float\",\"duration\":1.5"));

    let mut plain_out = Vec::new();
    let code2 = run(&os(&["ask", &path_str]), &mut plain_out);
    assert_eq!(code2, CLEAN);
    let plain_text = String::from_utf8(plain_out).expect("utf8");
    assert!(plain_text.contains("GoldTrim"));
    assert!(plain_text.contains("Float: 1.50s"));

    let bad_path = dir.join("broken.glb");
    fs::write(&bad_path, b"not a valid glb").expect("write bad glb");
    let bad_str = bad_path.to_string_lossy().into_owned();
    let mut bad_out = Vec::new();
    let bad_code = run(&os(&["ask", &bad_str, "--json"]), &mut bad_out);
    assert_eq!(bad_code, REFUSED);
    let bad_text = String::from_utf8(bad_out).expect("utf8");
    assert!(bad_text.contains("\"error\":"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_extracts_ids_from_parsed_syntax_and_handles_edge_cases() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-syntax-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("assets")).expect("mkdir assets");
    fs::create_dir_all(dir.join("shaders")).expect("mkdir shaders");

    // 520 non-inventoried asset files must not crowd out main.pr.
    for i in 0..520 {
        fs::write(dir.join(format!("assets/img_{i:04}.png")), b"png").expect("write png");
    }

    // Imported component with an `id` prop: `Badge(id="prop_val")` is a prop, not an element ID.
    fs::write(
        dir.join("badge.pr"),
        "component Badge\n  props\n    id: string\n  view\n    text id\n",
    )
    .expect("write badge");
    fs::write(
        dir.join("main.pr"),
        "use Badge from \"badge\"\ncomponent App\n  view\n    column id=\"root_box\"\n      text \"Read id= here\" id=\"title\"\n      Badge(id=\"prop_val\")\n",
    )
    .expect("write main");
    // Uppercase .GLB extension must be discovered in folder mode.
    fs::write(dir.join("TROPHY.GLB"), minimal_glb_with_material_and_animation())
        .expect("write uppercase glb");
    // Unsupported direct file must be refused.
    let readme = dir.join("README.md");
    fs::write(&readme, "# Readme\n").expect("write readme");

    let mut readme_out = Vec::new();
    let readme_code = run(&os(&["ask", &readme.to_string_lossy(), "--json"]), &mut readme_out);
    assert_eq!(readme_code, WRONG);

    #[cfg(unix)]
    {
        let outside = std::env::temp_dir().join(format!(
            "primer-ask-outside-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(outside.join("secret.pr"), "component Secret\n  view\n    box id=\"leaked\"\n")
            .expect("write secret");
        std::os::unix::fs::symlink(outside.join("secret.pr"), dir.join("linked.pr"))
            .expect("symlink");

        let mut out = Vec::new();
        let code = run(&os(&["ask", &dir.to_string_lossy(), "--json"]), &mut out);
        assert_eq!(code, CLEAN);
        let text = String::from_utf8(out).expect("utf8");
        assert!(text.contains("\"truncated\":false"), "unexpected: {text}");
        assert!(text.contains("\"root_box\""), "unexpected: {text}");
        assert!(text.contains("\"title\""), "unexpected: {text}");
        assert!(!text.contains("\"prop_val\""), "prop id leaked: {text}");
        assert!(!text.contains("\"leaked\""), "symlinked file leaked: {text}");
        assert!(text.contains("\"path\":\"TROPHY.GLB\""), "missing uppercase GLB: {text}");

        let _ = fs::remove_dir_all(&outside);
    }

    // Invalid UTF-8 shader in folder mode must report an error and return REFUSED.
    fs::write(dir.join("shaders/bad_utf8.wgsl"), [0xff, 0xfe, 0xfd]).expect("write bad utf8");
    let mut err_out = Vec::new();
    let err_code = run(&os(&["ask", &dir.to_string_lossy(), "--json"]), &mut err_out);
    assert_eq!(err_code, REFUSED);
    let err_text = String::from_utf8(err_out).expect("utf8");
    assert!(err_text.contains("\"path\":\"shaders/bad_utf8.wgsl\",\"error\":"), "unexpected: {err_text}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_large_bounds_emit_valid_finite_json_radius() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-large-bounds-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1e20f32, 0.0, 0.0, 0.0, 1e20f32, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1e20,1e20,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);

    let glb_path = dir.join("huge.glb");
    fs::write(&glb_path, glb).expect("write huge glb");

    let mut out = Vec::new();
    let code = run(&os(&["ask", &glb_path.to_string_lossy(), "--json"]), &mut out);
    assert_eq!(code, CLEAN);
    let text = String::from_utf8(out).expect("utf8");
    assert!(!text.contains("inf") && !text.contains("NaN"), "invalid JSON number: {text}");
    assert!(text.contains("\"radius\":"), "missing radius: {text}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_reflects_multiline_wgsl_textures_and_reports_primer_parse_errors() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-multiline-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    let wgsl_path = dir.join("multiline.wgsl");
    fs::write(
        &wgsl_path,
        "@group(1)\n@binding(2)\nvar art: texture_2d<f32>;\n@fragment\nfn fs_main(in: NuxVert) -> @location(0) vec4<f32> {\n    return textureSample(art, art_sampler, in.uv);\n}\n",
    )
    .expect("write multiline wgsl");
    let mut wgsl_out = Vec::new();
    let wgsl_code = run(&os(&["ask", &wgsl_path.to_string_lossy(), "--json"]), &mut wgsl_out);
    assert_eq!(wgsl_code, CLEAN);
    let wgsl_text = String::from_utf8(wgsl_out).expect("utf8");
    assert!(wgsl_text.contains("\"name\":\"art\",\"binding\":2"), "missing multiline texture: {wgsl_text}");

    let bad_pr = dir.join("broken.pr");
    fs::write(&bad_pr, "component Broken\n\ttext \"tabs are refused\"\n").expect("write broken pr");
    let mut pr_out = Vec::new();
    let pr_code = run(&os(&["ask", &bad_pr.to_string_lossy(), "--json"]), &mut pr_out);
    assert_eq!(pr_code, REFUSED);
    let pr_text = String::from_utf8(pr_out).expect("utf8");
    assert!(pr_text.contains("\"problems\":["), "expected parse problems: {pr_text}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_single_file_mode_resolves_peer_imports() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-single-peers-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("components")).expect("mkdir");

    fs::write(
        dir.join("components/badge.pr"),
        "component Badge\n  props\n    id: string\n  view\n    text id\n",
    )
    .expect("write badge.pr");
    let main_path = dir.join("main.pr");
    fs::write(
        &main_path,
        "use Badge from \"components/badge\"\n\ncomponent Home\n  view\n    column id=\"root_box\"\n      Badge(id=\"prop_id_not_element\")\n      text \"Hi\" id=\"greeting\"\n",
    )
    .expect("write main.pr");

    let mut out = Vec::new();
    let code = run(&os(&["ask", &main_path.to_string_lossy(), "--json"]), &mut out);
    assert_eq!(code, CLEAN);
    let text = String::from_utf8(out).expect("utf8");
    assert!(text.contains("\"root_box\""), "missing root_box: {text}");
    assert!(text.contains("\"greeting\""), "missing greeting: {text}");
    assert!(
        !text.contains("\"prop_id_not_element\""),
        "single-file peer import resolution should exclude component `id` prop: {text}"
    );

    // Symlinked parent directories must never be traversed when resolving peer `.pr` imports.
    #[cfg(unix)]
    {
        let outside = std::env::temp_dir().join(format!(
            "primer-ask-single-peers-outside-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).expect("mkdir outside");
        fs::write(
            outside.join("secret_badge.pr"),
            "component SecretBadge\n  props\n    id: string\n  view\n    text id\n",
        )
        .expect("write outside secret_badge.pr");
        std::os::unix::fs::symlink(&outside, dir.join("linked_dir")).expect("symlink dir");
        let linked_main = dir.join("linked_main.pr");
        fs::write(
            &linked_main,
            "use SecretBadge from \"linked_dir/secret_badge\"\n\ncomponent LinkedHome\n  view\n    column id=\"root_box\"\n      SecretBadge(id=\"symlink_peer_ignored\")\n",
        )
        .expect("write linked_main.pr");

        let mut linked_out = Vec::new();
        let linked_code = run(&os(&["ask", &linked_main.to_string_lossy(), "--json"]), &mut linked_out);
        assert_eq!(linked_code, CLEAN);
        let linked_text = String::from_utf8(linked_out).expect("utf8");
        // Because `linked_dir` is a symlinked directory, `SecretBadge` is not loaded from outside,
        // so `id="symlink_peer_ignored"` is treated as a regular use `id`, proving traversal was blocked.
        assert!(
            linked_text.contains("\"symlink_peer_ignored\""),
            "symlinked parent directory must not be followed: {linked_text}"
        );
        let _ = fs::remove_dir_all(&outside);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_eval_returns_exact_bounds_text_size_path_length_and_inputs() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-eval-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("shaders")).expect("mkdir shaders");
    fs::create_dir_all(dir.join("models")).expect("mkdir models");

    fs::write(
        dir.join("shaders/aurora.wgsl"),
        r#"
struct Inputs {
    /// default=0.6 range=0..4
    speed: f32,
    /// color default=#2288cc
    tint: vec4<f32>,
    /// default=0.8 range=0..1
    intensity: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let wave = 0.5 + 0.5 * sin(nux.time * input.speed + in.uv.x * 6.28318);
    return vec4<f32>(input.tint.rgb * wave * input.intensity, 1.0);
}
"#,
    )
    .expect("write aurora.wgsl");

    fs::write(
        dir.join("models/trophy.glb"),
        minimal_glb_with_material_and_animation(),
    )
    .expect("write trophy.glb");

    fs::write(
        dir.join("main.pr"),
        r##"use shader, model3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state speed = 1.25
  view
    column width=390 height=844
      box id="cta" width=200 height=48
        text "Continue"
      box id="clipped" width=200 height=40 margin-left=290
      box width=120
        text "A long headline that wraps cleanly across multiple lines inside a narrow container" id="wrapped_headline" font-size=18
      text "Short" id="short_headline" font-size=18
      svg id="route_svg" viewBox="0 0 100 100" width=100 height=100
        path id="route_path" d="M 0 0 L 60 0 L 60 40" fill="none" stroke="#ffffff" stroke-width=4
      shader "shaders/aurora.wgsl" id="aurora" width=320 height=160 speed=speed tint=#3366ff
      model3d "models/trophy.glb" id="trophy" width=160 height=160 yaw=15 auto-rotate=60
"##,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();

    // 1. `bounds` via `--eval` and `--bounds` shortcut (fully inside viewport).
    let mut out = Vec::new();
    let code = run(
        &os(&["ask", &dir_str, "--eval", r#"{"element":"cta","read":"bounds"}"#, "--viewport", "390x844"]),
        &mut out,
    );
    assert_eq!(code, CLEAN, "bounds eval failed: {}", String::from_utf8_lossy(&out));
    let bounds: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    assert_eq!(bounds["read"], "bounds");
    assert!((bounds["width"].as_f64().unwrap() - 200.0).abs() < 0.5, "got {bounds}");
    assert!((bounds["height"].as_f64().unwrap() - 48.0).abs() < 0.5, "got {bounds}");
    assert_eq!(bounds["viewport"], serde_json::json!([390.0, 844.0]));
    assert!((bounds["inside"].as_f64().unwrap() - 1.0).abs() < 1e-4, "got {bounds}");

    // 1b. Partially off-screen box (`margin-left=290`, `width=200` in 390px viewport -> 100/200 = 0.5 inside).
    let mut clipped_out = Vec::new();
    let clipped_code = run(
        &os(&["ask", &dir_str, "--bounds", "clipped", "--viewport", "390x844", "--json"]),
        &mut clipped_out,
    );
    assert_eq!(clipped_code, CLEAN, "clipped bounds failed: {}", String::from_utf8_lossy(&clipped_out));
    let clipped: serde_json::Value = serde_json::from_slice(&clipped_out).expect("valid json");
    assert!(
        (clipped["inside"].as_f64().unwrap() - 0.5).abs() < 0.02,
        "expected inside ~0.5 for half-clipped box, got {clipped}"
    );

    // 2. `text.size` via `--eval` (multi-line wrapped text) and `--text-size` shortcut (single-line).
    let mut wrap_out = Vec::new();
    let wrap_code = run(
        &os(&["ask", &dir_str, "--eval", r#"{"text":"wrapped_headline","read":"size"}"#, "--viewport", "390x844"]),
        &mut wrap_out,
    );
    assert_eq!(wrap_code, CLEAN, "wrapped text eval failed: {}", String::from_utf8_lossy(&wrap_out));
    let wrap: serde_json::Value = serde_json::from_slice(&wrap_out).expect("valid json");
    assert_eq!(wrap["read"], "text.size");
    assert!(wrap["width"].as_f64().unwrap() > 20.0, "got {wrap}");
    assert!(wrap["height"].as_f64().unwrap() > 30.0, "got {wrap}");
    assert!(wrap["lines"].as_u64().unwrap() >= 3, "expected wrapped lines >= 3, got {wrap}");

    let mut short_out = Vec::new();
    let short_code = run(
        &os(&["ask", &dir_str, "--text-size", "short_headline", "--viewport", "390x844", "--json"]),
        &mut short_out,
    );
    assert_eq!(short_code, CLEAN, "short text eval failed: {}", String::from_utf8_lossy(&short_out));
    let short: serde_json::Value = serde_json::from_slice(&short_out).expect("valid json");
    assert_eq!(short["lines"].as_u64(), Some(1), "expected single line, got {short}");
    assert!(short["width"].as_f64().unwrap() > 10.0, "got {short}");
    assert!(short["height"].as_f64().unwrap() > 10.0, "got {short}");

    // 3. `path.length` via `--eval` (`M 0 0 L 60 0 L 60 40` => exact arc length 100.0).
    let mut path_out = Vec::new();
    let path_code = run(
        &os(&["ask", &dir_str, "--eval", r#"{"path":"route_svg","read":"length"}"#, "--viewport", "390x844"]),
        &mut path_out,
    );
    assert_eq!(path_code, CLEAN, "path length eval failed: {}", String::from_utf8_lossy(&path_out));
    let path_json: serde_json::Value = serde_json::from_slice(&path_out).expect("valid json");
    assert_eq!(path_json["read"], "path.length");
    assert!(
        (path_json["length"].as_f64().unwrap() - 100.0).abs() < 0.5,
        "expected exact arc length 100.0, got {path_json}"
    );
    assert_eq!(path_json["contours"].as_u64(), Some(1), "got {path_json}");

    // 4. `inputs` for `shader` across `at: [0, 0.5, 1.0]` (evaluates live state + default + advancing shader clock).
    let mut shader_out = Vec::new();
    let shader_code = run(
        &os(&[
            "ask",
            &dir_str,
            "--eval",
            r#"{"shader":"aurora","read":"inputs","at":[0,0.5,1.0]}"#,
            "--viewport",
            "390x844",
        ]),
        &mut shader_out,
    );
    assert_eq!(shader_code, CLEAN, "shader inputs eval failed: {}", String::from_utf8_lossy(&shader_out));
    let shader_json: serde_json::Value = serde_json::from_slice(&shader_out).expect("valid json");
    assert_eq!(shader_json["kind"], "shader");
    let samples = shader_json["samples"].as_array().expect("samples array");
    assert_eq!(samples.len(), 3);
    assert!((samples[0]["time"].as_f64().unwrap() - 0.0).abs() < 1e-3, "got {shader_json}");
    assert!((samples[1]["time"].as_f64().unwrap() - 0.5).abs() < 0.03, "got {shader_json}");
    assert!((samples[2]["time"].as_f64().unwrap() - 1.0).abs() < 0.03, "got {shader_json}");
    assert!((samples[0]["values"]["speed"].as_f64().unwrap() - 1.25).abs() < 1e-4, "got {shader_json}");
    assert!((samples[0]["values"]["intensity"].as_f64().unwrap() - 0.8).abs() < 1e-4, "default intensity missing: {shader_json}");
    assert_eq!(samples[0]["values"]["tint"], "#3366ff", "got {shader_json}");

    // 5. `inputs` for `model3d` via `--inputs trophy --at 0,0.5,1.0 --json` (yaw starts at 15, auto-rotate=60 deg/s -> 15, 45, 75).
    let mut model_out = Vec::new();
    let model_code = run(
        &os(&["ask", &dir_str, "--inputs", "trophy", "--at", "0,0.5,1.0", "--json"]),
        &mut model_out,
    );
    assert_eq!(model_code, CLEAN, "model3d inputs eval failed: {}", String::from_utf8_lossy(&model_out));
    let model_json: serde_json::Value = serde_json::from_slice(&model_out).expect("valid json");
    assert_eq!(model_json["kind"], "model3d");
    let msamples = model_json["samples"].as_array().expect("model samples");
    assert_eq!(msamples.len(), 3);
    assert!((msamples[0]["values"]["yaw"].as_f64().unwrap() - 15.0).abs() < 0.5, "got {model_json}");
    assert!((msamples[1]["values"]["yaw"].as_f64().unwrap() - 45.0).abs() < 1.5, "got {model_json}");
    assert!((msamples[2]["values"]["yaw"].as_f64().unwrap() - 75.0).abs() < 1.5, "got {model_json}");

    // 6. `nux help` mentions `--eval`, `--bounds`, `--text-size`, and `--inputs`.
    let mut help_out = Vec::new();
    let help_code = run(&os(&["help"]), &mut help_out);
    assert_eq!(help_code, CLEAN);
    let help_text = String::from_utf8(help_out).expect("utf8");
    assert!(help_text.contains("--eval"), "help missing --eval: {help_text}");
    assert!(help_text.contains("--bounds"), "help missing --bounds: {help_text}");
    assert!(help_text.contains("--text-size"), "help missing --text-size: {help_text}");
    assert!(help_text.contains("--inputs"), "help missing --inputs: {help_text}");

    // 7. Targeting an inner `<path id="route_path">` directly via `--path-length` shortcut works identically.
    let mut inner_path_out = Vec::new();
    let inner_path_code = run(
        &os(&["ask", &dir_str, "--path-length", "route_path", "--json"]),
        &mut inner_path_out,
    );
    assert_eq!(inner_path_code, CLEAN, "inner path-length failed: {}", String::from_utf8_lossy(&inner_path_out));
    let inner_path_json: serde_json::Value = serde_json::from_slice(&inner_path_out).expect("valid json");
    assert!((inner_path_json["length"].as_f64().unwrap() - 100.0).abs() < 0.5, "got {inner_path_json}");

    // 8. Missing element ID returns REFUSED with JSON error; invalid --eval JSON returns WRONG.
    let mut missing_out = Vec::new();
    let missing_code = run(
        &os(&["ask", &dir_str, "--bounds", "does_not_exist", "--json"]),
        &mut missing_out,
    );
    assert_eq!(missing_code, REFUSED);
    let missing_json: serde_json::Value = serde_json::from_slice(&missing_out).expect("valid json");
    assert!(missing_json["error"].as_str().unwrap_or("").contains("does_not_exist"));

    let mut bad_eval_out = Vec::new();
    let bad_eval_code = run(
        &os(&["ask", &dir_str, "--eval", "{not valid json"]),
        &mut bad_eval_out,
    );
    assert_eq!(bad_eval_code, WRONG);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_eval_supports_component_preview_and_animated_bounds() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-eval-standalone-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    fs::write(
        dir.join("main.pr"),
        r#"routes nav
  card "/"

event client opened()

keyframes slide
  from
    translate="0 0"
  to
    translate="100 0"

component App
  on opened
    show
  action show
    nav = push(nav, path("card"))
  view
    for e in stack(nav) key=e.id
      Card()

component Card
  view
    column width=300 height=200
      box id="pill" width=80 height=32 animation="slide 1s linear"
        text "Ready" id="label"
"#,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();
    let mut out = Vec::new();
    let code = run(
        &os(&[
            "ask",
            &dir_str,
            "--eval",
            r#"{"element":"pill","read":"bounds","at":[0,0.5],"component":"Card"}"#,
            "--viewport",
            "300x200",
        ]),
        &mut out,
    );
    assert_eq!(code, CLEAN, "component preview eval failed: {}", String::from_utf8_lossy(&out));
    let parsed: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    let samples = parsed["samples"].as_array().expect("samples");
    assert_eq!(samples.len(), 2);
    let x0 = samples[0]["x"].as_f64().unwrap();
    let x1 = samples[1]["x"].as_f64().unwrap();
    assert!((x0 - 0.0).abs() < 1.0, "expected x0 ~0, got {parsed}");
    assert!((x1 - 50.0).abs() < 4.0, "expected x1 ~50 at t=0.5s, got {parsed}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_eval_advances_tasks_mounts_before_clock_skips_server_entries_clamps_uniforms_and_dedupes_svg_paint() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-eval-regressions-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("shaders")).expect("mkdir");

    // Shader with a ranged input (`clamped_in`) and an unbound field with no explicit default (`bare_in`).
    fs::write(
        dir.join("shaders/check.wgsl"),
        r#"struct Inputs {
  /// default=0.5 range=0..1
  clamped_in: f32,
  bare_in: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  return vec4<f32>(input.clamped_in, input.bare_in, fract(nux.time), 1.0);
}
"#,
    )
    .expect("write shader");

    // Experience with:
    // - A server entry listed BEFORE the client entry (default must pick client; explicit server must explain clearly)
    // - A delayed task (100ms) that resizes `growing_box` from 40 to 80 points
    // - A shader with out-of-range state value (2.0 -> clamped to 1.0) and an unbound `bare_in` (default 0.0)
    // - Two identical closed SVG paths: one plain fill+stroke, one fill + `stroke-dasharray="10 10"`
    fs::write(
        dir.join("main.pr"),
        r##"use shader from "nux/graphics"

routes nav
  home "/"

event server webhook_fired()
event client app_opened()

component App
  state box_w = 40

  on webhook_fired
    noop

  on app_opened
    show

  task grow_later  when box_w == 40
    after(100ms, widen)

  action noop
    exit

  action show
    nav = push(nav, path("home"))

  action widen
    box_w = 80

  view
    for e in stack(nav) key=e.id
      Home(box_w=box_w)

component Home
  props
    box_w: number
  state raw_level = 2.0

  view
    column width=300 height=400 gap=8
      box id="growing_box" width=box_w height=24
      shader "shaders/check.wgsl" id="fx" width=100 height=40 clamped_in=raw_level
      svg id="solid_svg" viewBox="0 0 100 60" width=100 height=60
        path id="solid_path" d="M 10 10 L 70 10 L 70 36 L 10 36 Z" fill="#334155" stroke="#ffffff" stroke-width=2
      svg id="dashed_svg" viewBox="0 0 100 60" width=100 height=60
        path id="dashed_path" d="M 10 10 L 70 10 L 70 36 L 10 36 Z" fill="#334155" stroke="#ffffff" stroke-width=2 stroke-dasharray="10 10"
"##,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();

    // 1. Default start skips server entry (`webhook_fired`) and runs `app_opened`;
    //    delayed 100ms task updates `growing_box` width from 40 (at 0s) to 80 (at 1s).
    let mut task_out = Vec::new();
    let task_code = run(
        &os(&["ask", &dir_str, "--bounds", "growing_box", "--at", "0,1", "--json"]),
        &mut task_out,
    );
    assert_eq!(task_code, CLEAN, "task eval failed: {}", String::from_utf8_lossy(&task_out));
    let task_json: serde_json::Value = serde_json::from_slice(&task_out).expect("valid json");
    let tsamples = task_json["samples"].as_array().expect("samples");
    assert_eq!(tsamples.len(), 2);
    assert!((tsamples[0]["width"].as_f64().unwrap() - 40.0).abs() < 0.5, "at t=0 expected 40, got {task_json}");
    assert!((tsamples[1]["width"].as_f64().unwrap() - 80.0).abs() < 0.5, "at t=1 expected 80 after 100ms task, got {task_json}");

    // 2. Explicit server event gives a clear diagnostic (never raw `OtherSide`).
    let mut srv_out = Vec::new();
    let srv_code = run(
        &os(&[
            "ask",
            &dir_str,
            "--eval",
            r#"{"element":"growing_box","read":"bounds","event":"webhook_fired"}"#,
            "--json",
        ]),
        &mut srv_out,
    );
    assert_eq!(srv_code, REFUSED);
    let srv_text = String::from_utf8(srv_out).expect("utf8");
    assert!(srv_text.contains("server"), "expected clear server diagnostic, got: {srv_text}");
    assert!(!srv_text.contains("OtherSide"), "raw OtherSide leaked: {srv_text}");

    // 3. Positive first timestamp (`--at 0.01`) matches `--at 0,0.01` because initial writes mount at t=0 first,
    //    AND `--inputs` reports packed/clamped uniform values (`clamped_in == 1.0`, `bare_in == 0.0`).
    let mut single_t_out = Vec::new();
    let single_t_code = run(
        &os(&["ask", &dir_str, "--inputs", "fx", "--at", "0.01", "--json"]),
        &mut single_t_out,
    );
    assert_eq!(single_t_code, CLEAN, "single --at 0.01 failed: {}", String::from_utf8_lossy(&single_t_out));
    let single_t_json: serde_json::Value = serde_json::from_slice(&single_t_out).expect("valid json");

    let mut dual_t_out = Vec::new();
    let dual_t_code = run(
        &os(&["ask", &dir_str, "--inputs", "fx", "--at", "0,0.01", "--json"]),
        &mut dual_t_out,
    );
    assert_eq!(dual_t_code, CLEAN, "dual --at 0,0.01 failed: {}", String::from_utf8_lossy(&dual_t_out));
    let dual_t_json: serde_json::Value = serde_json::from_slice(&dual_t_out).expect("valid json");

    let t_single = single_t_json["time"].as_f64().unwrap();
    let t_dual_1 = dual_t_json["samples"][1]["time"].as_f64().unwrap();
    assert!((t_single - 0.01).abs() < 1e-4, "expected time ~0.01 for --at 0.01, got {single_t_json}");
    assert!((t_single - t_dual_1).abs() < 1e-4, "time mismatch between --at 0.01 ({t_single}) and --at 0,0.01 ({t_dual_1})");
    assert!((single_t_json["values"]["clamped_in"].as_f64().unwrap() - 1.0).abs() < 1e-5, "expected clamped_in == 1.0, got {single_t_json}");
    assert!((single_t_json["values"]["bare_in"].as_f64().unwrap() - 0.0).abs() < 1e-5, "expected unbound bare_in == 0.0, got {single_t_json}");

    // 4. `path.length` measures a logical SVG path once even when fill + `stroke-dasharray` splits paint shapes.
    let mut solid_out = Vec::new();
    let solid_code = run(
        &os(&["ask", &dir_str, "--path-length", "solid_path", "--json"]),
        &mut solid_out,
    );
    assert_eq!(solid_code, CLEAN, "solid path-length failed: {}", String::from_utf8_lossy(&solid_out));
    let solid_json: serde_json::Value = serde_json::from_slice(&solid_out).expect("valid json");

    let mut dashed_out = Vec::new();
    let dashed_code = run(
        &os(&["ask", &dir_str, "--path-length", "dashed_path", "--json"]),
        &mut dashed_out,
    );
    assert_eq!(dashed_code, CLEAN, "dashed path-length failed: {}", String::from_utf8_lossy(&dashed_out));
    let dashed_json: serde_json::Value = serde_json::from_slice(&dashed_out).expect("valid json");

    let solid_len = solid_json["length"].as_f64().unwrap();
    let dashed_len = dashed_json["length"].as_f64().unwrap();
    assert!((solid_len - 172.0).abs() < 1.0, "expected perimeter ~172, got {solid_json}");
    assert!((dashed_len - solid_len).abs() < 0.5, "dashed path length {dashed_len} diverged from solid {solid_len}: {dashed_json}");
    assert_eq!(solid_json["contours"].as_u64(), Some(1));
    assert_eq!(dashed_json["contours"].as_u64(), Some(1), "dashed stroke must not inflate contour count: {dashed_json}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_delivers_scene3d_events_and_reports_effective_owes_time() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-scene3d-events-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("scripts")).expect("mkdir scripts");
    fs::create_dir_all(dir.join("shaders")).expect("mkdir shaders");
    fs::write(
        dir.join("shaders/glow.wgsl"),
        r#"
struct Inputs {
    /// default=0.5 range=0..1
    strength: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv) * vec4<f32>(1.0 + input.strength * 0.01, 1.0, 1.0, 1.0);
}
"#,
    )
    .expect("write glow.wgsl");
    fs::write(
        dir.join("scripts/ready.luau"),
        r#"
type Inputs = {
    entityCount: Input<number>,
}
type Events = {
    ready: Event<number>,
    armWake: Event,
}
return function(scene: Scene3D<Inputs, Events>)
    local armed = false
    return {
        update = function(self: Inputs)
            scene:emit("ready", 2.5)
        end,
        advance = function(self: Inputs, dt: number): boolean
            if not armed and dt > 0 then
                armed = true
                scene:emit("armWake")
            end
            return true
        end,
    }
end
"#,
    )
    .expect("write ready.luau");
    fs::write(
        dir.join("main.pr"),
        r##"
use scene3d, shader-effect from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  state exp = 1.0
  state bar_w = 40
  state wake_armed = false
  state wake_exp = 1.0

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action on_ready(val: number)
    exp = val
    bar_w = 180

  action arm_wake
    wake_armed = true

  task wake_later  when wake_armed
    after(1s, bump_wake)

  action bump_wake
    wake_exp = 3.25

  view
    for e in stack(nav) key=e.id
      Home(exp=exp, bar_w=bar_w, wake_exp=wake_exp, on_ready=on_ready, arm_wake=arm_wake)

component Home
  props
    exp: number
    bar_w: number
    wake_exp: number
    on_ready: action(number)
    arm_wake: action

  view
    column width=300 height=500 gap=8
      box id="bar" width=bar_w height=20
      scene3d "scripts/ready.luau" id="arena" width=200 height=200 paused=true exposure=exp entityCount=42 ready=on_ready armWake=arm_wake
        shader-effect "shaders/glow.wgsl" id="arena_glow" strength=0.5
      scene3d "scripts/ready.luau" id="ticker" width=200 height=200 exposure=wake_exp entityCount=7 ready=on_ready armWake=arm_wake
"##,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();

    // 1. `--inputs arena` resolves to `kind: "scene3d"` (not nested `shader-effect`), keeps
    //    authored `entityCount=42` under `values` distinct from `diagnostics.entityCount=0`,
    //    and observes post-event `exposure=2.5` and effective `owesTime=false` while paused.
    let mut in_out = Vec::new();
    let in_code = run(&os(&["ask", &dir_str, "--inputs", "arena", "--json"]), &mut in_out);
    assert_eq!(in_code, CLEAN, "scene3d --inputs failed: {}", String::from_utf8_lossy(&in_out));
    let in_json: serde_json::Value = serde_json::from_slice(&in_out).expect("valid json");
    assert_eq!(in_json["kind"].as_str(), Some("scene3d"), "nested shader-effect must not shadow scene3d: {in_json}");
    assert_eq!(in_json["values"]["entityCount"].as_f64(), Some(42.0), "authored input must not be clobbered by diagnostic: {in_json}");
    assert_eq!(in_json["diagnostics"]["entityCount"].as_u64(), Some(0), "diagnostic entityCount must stay distinct: {in_json}");
    let exp = in_json["diagnostics"]["exposure"].as_f64().unwrap();
    assert!((exp - 2.5).abs() < 1e-4, "expected post-event exposure=2.5, got {in_json}");
    assert_eq!(
        in_json["diagnostics"]["owesTime"].as_bool(),
        Some(false),
        "paused scene3d must report effective owesTime=false: {in_json}"
    );

    // 2. `--bounds` observes the sibling box width updated by the `ready` event handler (40 -> 180).
    let mut b_out = Vec::new();
    let b_code = run(&os(&["ask", &dir_str, "--bounds", "bar", "--json"]), &mut b_out);
    assert_eq!(b_code, CLEAN, "bar --bounds failed: {}", String::from_utf8_lossy(&b_out));
    let b_json: serde_json::Value = serde_json::from_slice(&b_out).expect("valid json");
    let w = b_json["width"].as_f64().unwrap();
    assert!((w - 180.0).abs() < 0.5, "expected post-event bar width=180, got {b_json}");

    // 3. A wake armed during a nonzero engine substep fires identically for `--at 2` and `--at 0.3,2`.
    let mut at2_out = Vec::new();
    let at2_code = run(&os(&["ask", &dir_str, "--inputs", "ticker", "--at", "2", "--json"]), &mut at2_out);
    assert_eq!(at2_code, CLEAN, "--at 2 failed: {}", String::from_utf8_lossy(&at2_out));
    let at2_json: serde_json::Value = serde_json::from_slice(&at2_out).expect("valid json");
    let exp_at2 = at2_json["diagnostics"]["exposure"].as_f64().unwrap();
    assert!((exp_at2 - 3.25).abs() < 1e-4, "expected wake-updated exposure=3.25 at --at 2, got {at2_json}");

    let mut split_out = Vec::new();
    let split_code = run(&os(&["ask", &dir_str, "--inputs", "ticker", "--at", "0.3,2", "--json"]), &mut split_out);
    assert_eq!(split_code, CLEAN, "--at 0.3,2 failed: {}", String::from_utf8_lossy(&split_out));
    let split_json: serde_json::Value = serde_json::from_slice(&split_out).expect("valid json");
    let exp_split = split_json["samples"][1]["diagnostics"]["exposure"].as_f64().unwrap();
    assert!((exp_split - 3.25).abs() < 1e-4, "expected identical wake-updated exposure=3.25 at --at 0.3,2, got {split_json}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_inspects_material3d_wgsl_and_reports_scene3d_luau_script_local_errors() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-material3d-luau-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    // 1. Lit Material3D with `vs_material` and `nux.time`.
    let dissolve_path = dir.join("dissolve.wgsl");
    fs::write(
        &dissolve_path,
        r#"
/// @hook material3d alpha=mask double_sided
@group(1) @binding(1) var noise_tex: texture_2d<f32>;

struct Inputs {
    /// default=0.0 range=0..1
    dissolve: f32,
}

fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position.y += sin(nux.time * 2.0) * 0.05;
    return out;
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(in);
    let n = textureSample(noise_tex, noise_tex_sampler, in.uv).r;
    mat.alpha = select(0.0, 1.0, n > input.dissolve);
    return mat;
}
"#,
    )
    .expect("write dissolve.wgsl");

    let mut d_json_out = Vec::new();
    let d_code = run(&os(&["ask", &dissolve_path.to_string_lossy(), "--json"]), &mut d_json_out);
    assert_eq!(d_code, CLEAN, "dissolve ask failed: {}", String::from_utf8_lossy(&d_json_out));
    let d_json: serde_json::Value = serde_json::from_slice(&d_json_out).expect("valid dissolve json");
    assert_eq!(d_json["hook"], "material3d");
    assert_eq!(d_json["entries"]["material3d"], true);
    assert_eq!(d_json["entries"]["material3dVertex"], true);
    assert_eq!(d_json["hasVertexHook"], true);
    assert_eq!(d_json["unlit"], false);
    assert_eq!(d_json["readsTime"], true);
    assert_eq!(d_json["reads"]["time"], true);

    let mut d_text_out = Vec::new();
    let d_text_code = run(&os(&["ask", &dissolve_path.to_string_lossy()]), &mut d_text_out);
    assert_eq!(d_text_code, CLEAN);
    let d_text = String::from_utf8(d_text_out).expect("utf8");
    assert!(d_text.contains("hook=material3d"), "got:\n{d_text}");
    assert!(d_text.contains("material3d=true"), "got:\n{d_text}");
    assert!(d_text.contains("material3d_vertex=true"), "got:\n{d_text}");
    assert!(d_text.contains("has_vertex_hook=true unlit=false"), "got:\n{d_text}");
    assert!(d_text.contains("time=true"), "got:\n{d_text}");

    // 2. Unlit Material3D without `vs_material`, reading `in.time`.
    let holo_path = dir.join("holo.wgsl");
    fs::write(
        &holo_path,
        r#"
/// @hook material3d alpha=blend
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    let pulse = 0.5 + 0.5 * sin(in.time * 3.0);
    return nux_unlit(vec3<f32>(0.2, pulse, 1.0), 0.9);
}
"#,
    )
    .expect("write holo.wgsl");

    let mut h_json_out = Vec::new();
    let h_code = run(&os(&["ask", &holo_path.to_string_lossy(), "--json"]), &mut h_json_out);
    assert_eq!(h_code, CLEAN);
    let h_json: serde_json::Value = serde_json::from_slice(&h_json_out).expect("valid holo json");
    assert_eq!(h_json["hook"], "material3d");
    assert_eq!(h_json["entries"]["material3d"], true);
    assert_eq!(h_json["entries"]["material3dVertex"], false);
    assert_eq!(h_json["hasVertexHook"], false);
    assert_eq!(h_json["unlit"], true);
    assert_eq!(h_json["readsTime"], true);

    // 3. Static lit Material3D (no vertex hook, not unlit, no time read).
    let static_path = dir.join("static_pbr.wgsl");
    fs::write(
        &static_path,
        r#"
/// @hook material3d
fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    return nux_pbr_default(in);
}
"#,
    )
    .expect("write static_pbr.wgsl");

    let mut s_json_out = Vec::new();
    let s_code = run(&os(&["ask", &static_path.to_string_lossy(), "--json"]), &mut s_json_out);
    assert_eq!(s_code, CLEAN);
    let s_json: serde_json::Value = serde_json::from_slice(&s_json_out).expect("valid static json");
    assert_eq!(s_json["hook"], "material3d");
    assert_eq!(s_json["hasVertexHook"], false);
    assert_eq!(s_json["unlit"], false);
    assert_eq!(s_json["readsTime"], false);

    // 4. Standalone `.luau` inspection reports script-local undeclared emits and computed `scene:audio(...)`
    // while cleanly cataloging literal `scene:audio("...")` asset dependencies.
    let bad_luau = dir.join("bad_scene.luau");
    fs::write(
        &bad_luau,
        r#"
type Inputs = { speed: Input<number> }
type Events = { ready: Event }
return function(scene: Scene3D<Inputs, Events>)
    local sfx = scene:audio("audio/hit.wav")
    local dyn_path = "audio/dyn.wav"
    local bad = scene:audio(dyn_path)
    scene:emit("nope")
    return {}
end
"#,
    )
    .expect("write bad_scene.luau");

    let mut bad_luau_out = Vec::new();
    let bad_luau_code = run(&os(&["ask", &bad_luau.to_string_lossy(), "--json"]), &mut bad_luau_out);
    assert_eq!(
        bad_luau_code,
        REFUSED,
        "standalone luau ask must refuse undeclared emit and computed scene:audio: {}",
        String::from_utf8_lossy(&bad_luau_out)
    );
    let bad_luau_json: serde_json::Value = serde_json::from_slice(&bad_luau_out).expect("valid luau json");
    assert_eq!(bad_luau_json["protocol"], "scene3d");
    assert_eq!(bad_luau_json["audio"], serde_json::json!(["audio/hit.wav"]));
    let problems = bad_luau_json["problems"].as_array().expect("problems array");
    assert!(
        problems.iter().any(|p| p["message"].as_str().unwrap_or("").contains(":audio(...)")),
        "missing computed :audio(...) problem: {bad_luau_json}"
    );
    assert!(
        problems.iter().any(|p| p["message"].as_str().unwrap_or("").contains("nope")),
        "missing undeclared emit problem: {bad_luau_json}"
    );

    // 5. Standalone `.luau` inspection discovers helper-loaded and emit-nested assets cleanly.
    let helper_luau = dir.join("helper_scene.luau");
    fs::write(
        &helper_luau,
        r#"
type Events = { ready: Event<boolean> }
local function load(s)
    return s:material("shaders/holo.wgsl")
end
return function(scene: Scene3D<{}, Events>)
    local _mat = load(scene)
    scene:emit("ready", scene:model("models/arena.glb") ~= nil)
    return {}
end
"#,
    )
    .expect("write helper_scene.luau");

    let mut helper_out = Vec::new();
    let helper_code = run(&os(&["ask", &helper_luau.to_string_lossy(), "--json"]), &mut helper_out);
    assert_eq!(helper_code, CLEAN, "helper luau ask failed: {}", String::from_utf8_lossy(&helper_out));
    let helper_json: serde_json::Value = serde_json::from_slice(&helper_out).expect("valid helper json");
    assert_eq!(helper_json["protocol"], "scene3d");
    assert_eq!(helper_json["materials"], serde_json::json!(["shaders/holo.wgsl"]));
    assert_eq!(helper_json["models"], serde_json::json!(["models/arena.glb"]));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_eval_supports_multi_bounds_preferences_and_scene3d_interaction_steps() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-scene3d-steps-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("scripts")).expect("mkdir scripts");
    fs::create_dir_all(dir.join("audio")).expect("mkdir audio");

    // Minimal valid PCM WAV header + 4 samples so asset bundling accepts audio/chime.wav.
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + 8).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&88200u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&8u32.to_le_bytes());
    wav.extend_from_slice(&[0u8; 8]);
    fs::write(dir.join("audio/chime.wav"), &wav).expect("write wav");

    fs::write(
        dir.join("scripts/stage.luau"),
        r#"
type Inputs = {
    tilt: Input<number>,
    accent: Input<Color>,
    wave: Input<Trigger>,
}

type Events = {
    tapped: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
    local chime = scene:audio("audio/chime.wav")
    local orb = scene:spawn(Mesh3D.sphere(0.8, 24, 16), {
        position = vector.create(0, 0, 0),
        tag = "orb",
    })
    scene.camera:setPosition(vector.create(0, 0, 4))
    scene.camera:lookAt(vector.create(0, 0, 0))
    scene.camera:perspective(45, 0.1, 20)

    local angle = 0
    return {
        tilt = 0,
        accent = 0xff112233,
        update = function(self: Inputs)
            orb:setRotation(vector.create(self.tilt, angle, 0))
        end,
        wave = function(self: Inputs)
            chime:play({ volume = 0.75, pitch = 1.1 })
        end,
        advance = function(self: Inputs, dt: number): boolean
            if scene.reducedMotion then
                return false
            end
            angle += dt
            orb:setRotation(vector.create(self.tilt, angle, 0))
            return true
        end,
        pointerDown = function(self: Inputs, ev: PointerEvent)
            local ray = scene.camera:screenToRay(ev.x, ev.y)
            local hit = scene:raycast(ray.origin, ray.dir, 20)
            if hit.hit and hit.tag == "orb" then
                chime:play({ volume = 0.85 })
                scene:emit("tapped", 1)
                ev:consume()
            end
        end,
    }
end
"#,
    )
    .expect("write stage.luau");

    fs::write(
        dir.join("main.pr"),
        r##"
use scene3d from "nux/graphics"

theme
  accent = "light-dark(#ff6600, #33ccff)"

routes nav
  stage "/"

event client opened()

component App
  state taps = 0
  state tilt = 0
  state wave_seq = 0

  on opened
    open

  action open
    nav = push(nav, path("stage"))

  action add_taps(n: number)
    taps = taps + n

  action do_wave
    wave_seq = wave_seq + 1

  action toggle_pose
    tilt = tilt == 0 ? 0.65 : 0

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Stage(
        taps=taps,
        tilt=tilt,
        wave_seq=wave_seq,
        add_taps=add_taps,
        do_wave=do_wave,
        toggle_pose=toggle_pose,
        close=close
      )

component Stage
  props
    taps: number
    tilt: number
    wave_seq: number
    add_taps: action(number)
    do_wave: action
    toggle_pose: action
    close: action

  view
    column id="page" width="100%" height="100%" padding=20 gap=12 align-items="center"
      text `High-fives: ${taps}` id="taps_label"
      scene3d "scripts/stage.luau" id="stage" width=320 height=240 reduce-motion="notify" tilt=tilt accent="accent" wave=wave_seq tapped=add_taps
      row gap=8
        button id="wave" width=90 height=44 press=do_wave
          text "Wave"
        button id="pose" width=110 height=44 press=toggle_pose
          text (tilt == 0 ? "Tilt Arm" : "Reset Arm")
        button id="close" width=90 height=44 press=close
          text "Done"
"##,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();

    // 1. Multi-ID `--bounds` and wildcard `--bounds *` work in one pass.
    let mut multi_out = Vec::new();
    let multi_code = run(
        &os(&["ask", &dir_str, "--bounds", "stage,taps_label,wave,pose,close", "--viewport", "390x844", "--json"]),
        &mut multi_out,
    );
    assert_eq!(multi_code, CLEAN, "multi --bounds failed: {}", String::from_utf8_lossy(&multi_out));
    let multi_json: serde_json::Value = serde_json::from_slice(&multi_out).expect("valid multi json");
    assert_eq!(
        multi_json["targets"],
        serde_json::json!(["stage", "taps_label", "wave", "pose", "close"])
    );
    assert_eq!(multi_json["bounds"]["stage"]["width"].as_f64(), Some(320.0));
    assert_eq!(multi_json["bounds"]["stage"]["height"].as_f64(), Some(240.0));
    assert_eq!(multi_json["bounds"]["close"]["inside"].as_f64(), Some(1.0));

    let mut all_out = Vec::new();
    let all_code = run(
        &os(&["ask", &dir_str, "--bounds", "*", "--viewport", "390x844", "--json"]),
        &mut all_out,
    );
    assert_eq!(all_code, CLEAN, "wildcard --bounds failed: {}", String::from_utf8_lossy(&all_out));
    let all_json: serde_json::Value = serde_json::from_slice(&all_out).expect("valid wildcard json");
    assert!(all_json["bounds"]["stage"].is_object(), "wildcard missing stage: {all_json}");
    assert!(all_json["bounds"]["wave"].is_object(), "wildcard missing wave: {all_json}");

    // 2. `--eval` accepts `target` alias + `prefersReducedMotion` + `prefersColorScheme`.
    let pref_query = r#"{"target":"stage","read":"inputs","at":[0,0.2],"prefersReducedMotion":true,"prefersColorScheme":"dark"}"#;
    let mut pref_out = Vec::new();
    let pref_code = run(
        &os(&["ask", &dir_str, "--eval", pref_query, "--viewport", "390x844", "--json"]),
        &mut pref_out,
    );
    assert_eq!(pref_code, CLEAN, "pref --eval failed: {}", String::from_utf8_lossy(&pref_out));
    let pref_json: serde_json::Value = serde_json::from_slice(&pref_out).expect("valid pref json");
    assert_eq!(pref_json["samples"][0]["values"]["accent"].as_str(), Some("#33ccff"));
    assert_eq!(pref_json["samples"][1]["diagnostics"]["owesTime"].as_bool(), Some(false));

    // 3. Interactive `steps`: raycast hit + raycast miss + button taps + live env toggle + close.
    let steps_query = r##"{
        "scene3d": "stage",
        "read": "inputs",
        "readTexts": ["taps_label", "pose"],
        "steps": [
            {"tap": "stage", "local": [160, 120]},
            {"tap": "stage", "local": [6, 6]},
            {"tap": "wave"},
            {"tap": "pose"},
            {"prefersReducedMotion": true, "prefersColorScheme": "dark"},
            {"wait": 0.1}
        ]
    }"##;
    let mut steps_out = Vec::new();
    let steps_code = run(
        &os(&["ask", &dir_str, "--eval", steps_query, "--viewport", "390x844", "--json"]),
        &mut steps_out,
    );
    assert_eq!(steps_code, CLEAN, "steps --eval failed: {}", String::from_utf8_lossy(&steps_out));
    let steps_json: serde_json::Value = serde_json::from_slice(&steps_out).expect("valid steps json");
    let sr = steps_json["stepResults"].as_array().expect("stepResults array");
    assert_eq!(sr.len(), 6, "unexpected stepResults: {steps_json}");

    // Step 0: center tap hits the sphere, consumes gesture, emits tapped(1), plays chime, updates HUD text.
    assert_eq!(sr[0]["consumed"].as_bool(), Some(true), "step 0 must consume: {}", sr[0]);
    assert_eq!(sr[0]["events"], serde_json::json!([{"name": "tapped", "payload": 1.0}]));
    assert_eq!(sr[0]["audio"][0]["path"].as_str(), Some("audio/chime.wav"));
    assert_eq!(sr[0]["audio"][0]["action"].as_str(), Some("play"));
    assert_eq!(sr[0]["texts"]["taps_label"].as_str(), Some("High-fives: 1"));

    // Step 1: corner tap misses the sphere, does not consume, emits nothing, HUD unchanged.
    assert_eq!(sr[1]["consumed"].as_bool(), Some(false), "step 1 must not consume: {}", sr[1]);
    assert_eq!(sr[1]["events"], serde_json::json!([]));
    assert_eq!(sr[1]["audio"], serde_json::json!([]));
    assert_eq!(sr[1]["texts"]["taps_label"].as_str(), Some("High-fives: 1"));

    // Step 2: tapping `wave` button triggers `do_wave` -> `wave` trigger -> plays audio/chime.wav.
    assert_eq!(sr[2]["audio"][0]["path"].as_str(), Some("audio/chime.wav"), "wave step audio: {}", sr[2]);

    // Step 3: tapping `pose` button toggles `tilt` to 0.65 and label to "Reset Arm".
    assert_eq!(sr[3]["texts"]["pose"].as_str(), Some("Reset Arm"), "pose step text: {}", sr[3]);

    // Post-steps sample reflects dark accent, tilt=0.65, wave=1, and reduced-motion owesTime=false.
    assert_eq!(steps_json["values"]["accent"].as_str(), Some("#33ccff"), "dark accent: {steps_json}");
    let tilt_val = steps_json["values"]["tilt"].as_f64().expect("tilt f64");
    assert!((tilt_val - 0.65).abs() < 1e-4, "tilt value: {steps_json}");
    assert_eq!(steps_json["values"]["wave"].as_u64(), Some(1), "wave trigger count: {steps_json}");
    assert_eq!(steps_json["diagnostics"]["owesTime"].as_bool(), Some(false), "reduced-motion sleep: {steps_json}");
    assert_eq!(steps_json["texts"]["taps_label"].as_str(), Some("High-fives: 1"));
    assert_eq!(steps_json["ended"].as_bool(), Some(false));

    // 4. Tapping `close` button ends the Experience cleanly.
    let close_query = r#"{"id":"stage","read":"bounds","steps":[{"tap":"close"}]}"#;
    let mut close_out = Vec::new();
    let close_code = run(
        &os(&["ask", &dir_str, "--eval", close_query, "--viewport", "390x844", "--json"]),
        &mut close_out,
    );
    assert_eq!(close_code, CLEAN, "close --eval failed: {}", String::from_utf8_lossy(&close_out));
    let close_json: serde_json::Value = serde_json::from_slice(&close_out).expect("valid close json");
    assert_eq!(close_json["ended"].as_bool(), Some(true), "expected ended=true: {close_json}");
    assert_eq!(
        close_json["stepResults"][0]["ended"].as_bool(),
        Some(true),
        "expected stepResults[0].ended=true: {close_json}"
    );

    // 5. Validation errors: multi-target on non-bounds read and bad prefersColorScheme are rejected.
    let mut bad_multi = Vec::new();
    let bad_multi_code = run(
        &os(&["ask", &dir_str, "--eval", r#"{"targets":["stage","wave"],"read":"inputs"}"#, "--json"]),
        &mut bad_multi,
    );
    assert_eq!(bad_multi_code, WRONG);

    let mut bad_scheme = Vec::new();
    let bad_scheme_code = run(
        &os(&["ask", &dir_str, "--eval", r#"{"id":"stage","read":"inputs","prefersColorScheme":"sepia"}"#, "--json"]),
        &mut bad_scheme,
    );
    assert_eq!(bad_scheme_code, WRONG);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_eval_haptics_action_only_mount_fractional_prepare_completion_visibility_and_explain() {
    let make_temp = |tag: &str| {
        let d = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("mkdir temp");
        d
    };
    // 1. Action-only folder with NO drawable component whose starting action only runs `haptic "selection"`.
    let dir1 = make_temp("ask-eval-haptics-action-only");
    fs::write(
        dir1.join("main.pr"),
        r#"event client ping()

component App
  on ping
    buzz_once
  action buzz_once
    haptic "selection"
"#,
    )
    .expect("write action-only main.pr");
    let dir1_str = dir1.to_string_lossy().into_owned();
    let mut out1 = Vec::new();
    let code1 = run(
        &os(&["ask", &dir1_str, "--eval", r#"{"read":"haptics","at":0}"#, "--json"]),
        &mut out1,
    );
    assert_eq!(code1, CLEAN, "action-only haptic eval failed: {}", String::from_utf8_lossy(&out1));
    let json1: serde_json::Value = serde_json::from_slice(&out1).expect("valid json1");
    let h1 = json1["haptics"].as_array().expect("haptics array");
    assert_eq!(h1.len(), 1, "expected 1 startup action haptic: {json1}");
    assert_eq!(h1[0]["kind"].as_str(), Some("preset"));
    assert_eq!(h1[0]["source"].as_str(), Some("action"));
    assert_eq!(h1[0]["preset"].as_str(), Some("selection"));
    assert_eq!(h1[0]["timeMs"].as_f64(), Some(0.0));
    let _ = fs::remove_dir_all(&dir1);

    // 2. Compiled `press=` handler end-to-end (direct action AND action-prop call site)
    //    emitting `prepare` on `pointerDown` and `preset` on `tap`, PLUS `0ms` mount pulse,
    //    `speed=2` fractional crossings (`1.0ms`, `4.5ms`), and two `3ms` pulses (`5ms`, `12ms`)
    //    within a single `1/60s` substep.
    let dir2 = make_temp("ask-eval-haptics-timing-and-prepare");
    fs::write(
        dir2.join("main.pr"),
        r#"keyframes mount_and_double
  0ms opacity=0.5
  100ms opacity=1
  haptic
    0ms duration=4ms intensity=0.8
    5ms duration=3ms intensity=0.6
    12ms duration=3ms intensity=0.7
    100ms duration=40ms intensity=0.95

keyframes fast_pair
  haptic
    2ms duration=1ms intensity=0.5
    9ms duration=1ms intensity=0.9
    20ms duration=1ms intensity=0.4

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  action root_buzz
    haptic "medium" intensity=0.7
  action plain_noop
    nav = nav
  view
    for e in stack(nav) key=e.id
      Home(on_prop_buzz=root_buzz, on_plain=plain_noop)

component ChildCard
  props
    on_press: action
  view
    button id="prop_btn" width=120 height=44 press=on_press
      text "Prop Buzz"

component Home
  props
    on_prop_buzz: action
    on_plain: action
  action direct_buzz
    haptic "success" intensity=0.9
  animator
    layer scaled
      entry
        to run
      state run animation="fast_pair" speed=2
  view
    column width="100%" height="100%"
      box id="hero" width=100 height=40 animation="mount_and_double"
        text "Hero"
      button id="direct_btn" width=120 height=44 press=direct_buzz
        text "Direct Buzz"
      ChildCard(on_press=on_prop_buzz)
      button id="plain_btn" width=120 height=44 press=on_plain
        text "Plain"
"#,
    )
    .expect("write timing main.pr");
    let dir2_str = dir2.to_string_lossy().into_owned();

    // 2a. Timestamp-only evaluation captures 0ms mount pulse, speed=2 fractional pulses (1.0ms, 4.5ms),
    //     two 3ms pulses (5.0ms, 12.0ms) inside one 1/60s substep, AND natural-completion terminal 100ms pulse
    //     with ZERO Stop emitted on natural completion!
    let mut out2a = Vec::new();
    let code2a = run(
        &os(&["ask", &dir2_str, "--eval", r#"{"read":"haptics","at":[0,0.016,0.12]}"#, "--json"]),
        &mut out2a,
    );
    assert_eq!(code2a, CLEAN, "timing eval failed: {}", String::from_utf8_lossy(&out2a));
    let json2a: serde_json::Value = serde_json::from_slice(&out2a).expect("valid json2a");
    let h2a = json2a["haptics"].as_array().expect("haptics array");
    let pulses: Vec<(f64, u64)> = h2a
        .iter()
        .filter(|e| e["kind"].as_str() == Some("pulse"))
        .map(|e| {
            (
                e["timeMs"].as_f64().unwrap_or(-1.0),
                e["durationMs"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let has_pulse = |want_t: f64, want_dur: u64| -> bool {
        pulses
            .iter()
            .any(|(t, d)| (*t - want_t).abs() < 0.05 && *d == want_dur)
    };
    assert!(has_pulse(0.0, 4), "missing 0ms mount pulse: {pulses:?}");
    assert!(has_pulse(1.0, 1), "missing speed=2 1.0ms fractional pulse: {pulses:?}");
    assert!(has_pulse(4.5, 1), "missing speed=2 4.5ms fractional pulse: {pulses:?}");
    assert!(has_pulse(5.0, 3), "missing 5ms 3ms-pulse in 1/60s substep: {pulses:?}");
    assert!(has_pulse(12.0, 3), "missing 12ms 3ms-pulse in 1/60s substep: {pulses:?}");
    assert!(
        has_pulse(100.0, 40),
        "natural completion of build_command_time_motion must preserve terminal 100% pulse: {pulses:?}"
    );
    assert!(
        !h2a.iter().any(|e| e["kind"].as_str() == Some("stop")),
        "natural completion of one-shot must not emit stop: {h2a:?}"
    );

    // 2b. `pointerDown` emits `prepare` on BOTH direct `press=direct_buzz` AND action-prop `press=on_press`,
    //     does NOT emit `prepare` on `plain_btn`, and `tap` emits action `preset` haptics.
    let prep_query = r#"{"read":"haptics","steps":[{"pointerDown":[10,10],"target":"direct_btn"},{"tap":"direct_btn"},{"pointerDown":[10,10],"target":"prop_btn"},{"tap":"prop_btn"},{"pointerDown":[10,10],"target":"plain_btn"}]}"#;
    let mut out2b = Vec::new();
    let code2b = run(
        &os(&["ask", &dir2_str, "--eval", prep_query, "--json"]),
        &mut out2b,
    );
    assert_eq!(code2b, CLEAN, "prepare eval failed: {}", String::from_utf8_lossy(&out2b));
    let json2b: serde_json::Value = serde_json::from_slice(&out2b).expect("valid json2b");
    let sr2b = json2b["stepResults"].as_array().expect("stepResults");
    assert!(
        sr2b[0]["haptics"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["kind"].as_str() == Some("prepare"))),
        "direct press= haptic button must emit Prepare on pointerDown: {}",
        sr2b[0]
    );
    assert!(
        sr2b[1]["haptics"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["kind"].as_str() == Some("preset") && e["preset"].as_str() == Some("success"))),
        "direct button tap must emit action preset haptic: {}",
        sr2b[1]
    );
    assert!(
        sr2b[2]["haptics"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["kind"].as_str() == Some("prepare"))),
        "action-prop press= haptic button must emit Prepare on pointerDown: {}",
        sr2b[2]
    );
    assert!(
        sr2b[3]["haptics"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["kind"].as_str() == Some("preset") && e["preset"].as_str() == Some("medium"))),
        "action-prop button tap must emit root action preset haptic: {}",
        sr2b[3]
    );
    assert!(
        sr2b[4]["haptics"]
            .as_array()
            .is_some_and(|arr| !arr.iter().any(|e| e["kind"].as_str() == Some("prepare"))),
        "non-haptic button must not emit Prepare on pointerDown: {}",
        sr2b[4]
    );
    let _ = fs::remove_dir_all(&dir2);

    // 3. Authored `exit-time=50%` interruption cancels mid-play haptic (`stop`),
    //    AND hiding the explicit player owner node cancels/suppresses both haptic-only
    //    and multi-descendant headed blocks!
    let dir3 = make_temp("ask-eval-haptics-interrupt-and-visibility");
    fs::write(
        dir3.join("main.pr"),
        r#"keyframes long_rumble
  haptic
    0ms duration=150ms intensity=0.9
    200ms duration=50ms intensity=0.8

keyframes quiet_rest
  "hide_btn"
    0ms opacity=1
    100ms opacity=1

keyframes headed_block
  "a"
    0ms opacity=0.5
    200ms opacity=1
  "b"
    0ms opacity=0.8
    200ms opacity=1
  haptic
    0ms duration=120ms intensity=0.7
    150ms duration=40ms intensity=0.8

routes nav
  home "/"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state show_player = true
  action hide
    show_player = false
  animator
    layer main
      entry
        to rumble
      state rumble animation="long_rumble"
        to quiet exit-time=50%
      state quiet animation="quiet_rest"
  view
    column width="100%" height="100%"
      button id="hide_btn" width=120 height=44 press=hide
        text "Hide"
      keep if show_player
        column id="headed_owner" animation="headed_block infinite"
          box id="a" width=40 height=20
            text "A"
          box id="b" width=40 height=20
            text "B"
"#,
    )
    .expect("write interrupt main.pr");
    let dir3_str = dir3.to_string_lossy().into_owned();
    let q3 = r#"{"read":"haptics","steps":[{"wait":0.05},{"tap":"hide_btn"},{"wait":0.16}]}"#;
    let mut out3 = Vec::new();
    let code3 = run(&os(&["ask", &dir3_str, "--eval", q3, "--json"]), &mut out3);
    assert_eq!(code3, CLEAN, "interrupt/visibility eval failed: {}", String::from_utf8_lossy(&out3));
    let json3: serde_json::Value = serde_json::from_slice(&out3).expect("valid json3");
    let sr3 = json3["stepResults"].as_array().expect("stepResults");
    let all3 = json3["haptics"].as_array().expect("haptics array");
    let stop_count = all3
        .iter()
        .filter(|e| e["kind"].as_str() == Some("stop"))
        .count();
    assert!(
        stop_count >= 2,
        "expected >= 2 stops (headed_owner unmount + animator exit-time=50% interruption), got {stop_count}: {all3:?}"
    );
    assert!(
        !sr3[2]["haptics"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|e| e["kind"].as_str() == Some("pulse"))),
        "interrupted animator and hidden headed_owner must not fire later pulses: {}",
        sr3[2]
    );
    let _ = fs::remove_dir_all(&dir3);

    // 4. `nux explain` covers `haptic` word and all 10 `haptic.*` refusal kinds.
    for topic in [
        "haptic",
        "haptic.preset",
        "haptic.intensity",
        "haptic.in_steps",
        "haptic.heading_twice",
        "haptic.heading_attr",
        "haptic.empty",
        "haptic.duration",
        "haptic.attr",
        "haptic.order",
        "haptic.overlap",
        "haptic.pattern",
        "haptic.twice",
    ] {
        let mut exp_out = Vec::new();
        let exp_code = run(&os(&["explain", topic, "--json"]), &mut exp_out);
        assert_eq!(
            exp_code, CLEAN,
            "`nux explain {topic}` failed: {}",
            String::from_utf8_lossy(&exp_out)
        );
    }
}

#[test]
fn primer_ask_eval_haptic_conditional_and_match_aliases() {
    let dir = std::env::temp_dir().join(format!("ask-eval-haptic-conditional-aliases-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir temp");

    fs::write(
        dir.join("brand.pr"),
        r#"haptic confirm = "success" intensity=0.8
haptic tap = "light" intensity=0.4
"#,
    )
    .expect("write brand.pr");
    fs::write(
        dir.join("main.pr"),
        r#"routes nav
  home "/"

event client opened()

component App
  state flag = true
  state picked: option<string> = none

  on opened
    start

  action start
    nav = push(nav, path("home"))

  action fire_cond
    haptic flag ? "confirm" : "error"

  action toggle_flag
    flag = not flag

  action fire_override
    haptic flag ? "confirm" : "error" intensity=0.25

  action fire_match
    haptic (match picked { case none => "confirm", case some(v) => v == "go" ? "tap" : "error" })

  action set_picked
    picked = some("go")

  view
    for e in stack(nav) key=e.id
      Home(
        on_cond=fire_cond,
        on_toggle=toggle_flag,
        on_override=fire_override,
        on_match=fire_match,
        on_set=set_picked
      )

component Home
  props
    on_cond: action
    on_toggle: action
    on_override: action
    on_match: action
    on_set: action
  view
    column width="100%" height="100%"
      button id="cond_btn" width=120 height=44 press=on_cond
        text "Cond"
      button id="toggle_btn" width=120 height=44 press=on_toggle
        text "Toggle"
      button id="override_btn" width=120 height=44 press=on_override
        text "Override"
      button id="match_btn" width=120 height=44 press=on_match
        text "Match"
      button id="set_btn" width=120 height=44 press=on_set
        text "Set"
"#,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();
    let query = r#"{"read":"haptics","steps":[{"tap":"cond_btn"},{"tap":"override_btn"},{"tap":"toggle_btn"},{"tap":"cond_btn"},{"tap":"match_btn"},{"tap":"set_btn"},{"tap":"match_btn"}]}"#;
    let mut out = Vec::new();
    let code = run(&os(&["ask", &dir_str, "--eval", query, "--json"]), &mut out);
    assert_eq!(code, CLEAN, "conditional alias eval failed: {}", String::from_utf8_lossy(&out));
    let json: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    let steps = json["stepResults"].as_array().expect("stepResults");
    let preset_event = |step_idx: usize| {
        steps[step_idx]["haptics"]
            .as_array()
            .expect("step haptics")
            .iter()
            .find(|e| e["kind"].as_str() == Some("preset"))
            .unwrap_or_else(|| panic!("expected preset haptic in step {step_idx}: {}", steps[step_idx]))
    };

    // Step 0: flag == true -> `confirm` resolves to `"success"` at default intensity `0.8`.
    let s0 = preset_event(0);
    assert_eq!(s0["preset"].as_str(), Some("success"));
    assert!((s0["intensity"].as_f64().expect("intensity") - 0.8).abs() < 1e-4, "s0={s0}");

    // Step 1: flag == true with explicit `intensity=0.25` -> `"success"` at `0.25`.
    let s1 = preset_event(1);
    assert_eq!(s1["preset"].as_str(), Some("success"));
    assert!((s1["intensity"].as_f64().expect("intensity") - 0.25).abs() < 1e-4, "s1={s1}");

    // Step 3: after toggling flag == false -> `"error"` at default intensity `1.0`.
    let s3 = preset_event(3);
    assert_eq!(s3["preset"].as_str(), Some("error"));
    assert!((s3["intensity"].as_f64().expect("intensity") - 1.0).abs() < 1e-4, "s3={s3}");

    // Step 4: match with `picked == none` -> `confirm` -> `"success"` at `0.8`.
    let s4 = preset_event(4);
    assert_eq!(s4["preset"].as_str(), Some("success"));
    assert!((s4["intensity"].as_f64().expect("intensity") - 0.8).abs() < 1e-4, "s4={s4}");

    // Step 6: match after `picked = "go"` -> `tap` -> `"light"` at `0.4`.
    let s6 = preset_event(6);
    assert_eq!(s6["preset"].as_str(), Some("light"));
    assert!((s6["intensity"].as_f64().expect("intensity") - 0.4).abs() < 1e-4, "s6={s6}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explain_registers_haptics_recipe() {
    let mut recipe_out = Vec::new();
    let recipe_code = run(&os(&["explain", "haptics", "--json"]), &mut recipe_out);
    assert_eq!(recipe_code, CLEAN, "`nux explain haptics` failed: {}", String::from_utf8_lossy(&recipe_out));
    let recipe_json: serde_json::Value = serde_json::from_slice(&recipe_out).expect("valid explain haptics json");
    let recipe_answers = recipe_json["answers"].as_array().expect("answers array");
    assert!(
        recipe_answers.iter().any(|a| {
            a["kind"].as_str() == Some("recipe")
                && a["name"].as_str() == Some("haptics")
                && a["file"].as_str() == Some("interaction/references/haptics.md")
        }),
        "expected haptics recipe answer: {recipe_json}"
    );

    for word in ["haptic", "intensity"] {
        let mut out = Vec::new();
        let code = run(&os(&["explain", word, "--json"]), &mut out);
        assert_eq!(code, CLEAN, "`nux explain {word}` failed: {}", String::from_utf8_lossy(&out));
        let json: serde_json::Value = serde_json::from_slice(&out).expect("valid explain word json");
        let answers = json["answers"].as_array().expect("answers array");
        assert!(
            answers.iter().any(|a| a["kind"].as_str() == Some("word") && a["text"].as_str() == Some(word)),
            "expected `{word}` to have a word answer: {json}"
        );
        assert!(
            answers.iter().any(|a| {
                a["kind"].as_str() == Some("recipe")
                    && a["name"].as_str() == Some("haptics")
                    && a["file"].as_str() == Some("interaction/references/haptics.md")
            }),
            "expected `{word}` to point to haptics recipe: {json}"
        );
    }

    let mut list_out = Vec::new();
    let list_code = run(&os(&["explain", "--json"]), &mut list_out);
    assert_eq!(list_code, CLEAN, "`nux explain --json` failed: {}", String::from_utf8_lossy(&list_out));
    let list_json: serde_json::Value = serde_json::from_slice(&list_out).expect("valid explain list json");
    assert!(
        list_json["recipes"]
            .as_array()
            .expect("recipes array")
            .iter()
            .any(|r| r["name"].as_str() == Some("haptics") && r["file"].as_str() == Some("interaction/references/haptics.md")),
        "expected haptics in explain --json recipes list"
    );
}

#[test]
fn primer_ask_resolves_media_lock_model3d_and_handles_direct_and_missing_glbs() {
    let base = std::env::temp_dir().join(format!(
        "primer-ask-model3d-media-lock-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);

    // 1. Experience using `"nuxie/media"` `model3d(...)` in both `<model3d>` and `<scene3d>`.
    let media_dir = base.join("media-lock-app");
    fs::create_dir_all(media_dir.join("scripts")).expect("mkdir scripts");
    fs::write(
        media_dir.join("media.pr"),
        r#"use model3d, Model3D from "nuxie/media"

source compass(): Model3D  needs server
  let mesh = model3d(model="tripo3d/h3.1/text-to-3d", prompt="brass compass")
  mesh
"#,
    )
    .expect("write media.pr");
    fs::write(
        media_dir.join("scripts/stage.luau"),
        r#"
type Inputs = {
    hero: Input<Model3d>,
}
type Events = {
    loaded: Event<string>,
}
return function(scene: Scene3D<Inputs, Events>)
    local spawned = false
    return {
        update = function(self: Inputs)
            if not spawned and self.hero ~= nil then
                spawned = true
                scene:spawn(self.hero)
                local clips = self.hero:clips()
                local first = if clips and #clips > 0 then clips[1] else "none"
                scene:emit("loaded", first)
            end
        end,
    }
end
"#,
    )
    .expect("write stage.luau");
    fs::write(
        media_dir.join("main.pr"),
        r#"use compass from "media"
use model3d, scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource hero = compass()
  state clip_name = "pending"

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action on_loaded(name: string)
    clip_name = name

  view
    for e in stack(nav) key=e.id
      Page(model=hero.address, clip_name=clip_name, on_loaded=on_loaded)

component Page
  props
    model: string
    clip_name: string
    on_loaded: action(string)

  view
    column width=390 height=844 gap=8
      text clip_name id="clip_label"
      model3d model id="compass" width=180 height=180 yaw=20 auto-rotate=60
      scene3d "scripts/stage.luau" id="stage" width=200 height=200 hero=model loaded=on_loaded
"#,
    )
    .expect("write main.pr");

    let media_dir_str = media_dir.to_string_lossy().into_owned();

    // 1a. Discover compiler recipe via `nux check --json`.
    let mut check_out = Vec::new();
    let check_code = run(&os(&["check", &media_dir_str, "--json"]), &mut check_out);
    assert_eq!(check_code, CLEAN, "check failed: {}", String::from_utf8_lossy(&check_out));
    let check_json: serde_json::Value = serde_json::from_slice(&check_out).expect("check json");
    let recipe = check_json["media_steps"][0]["recipe"]
        .as_str()
        .expect("model3d recipe hash")
        .to_owned();

    // 1b. Before `media.lock` exists (unresolved stand-in), `nux ask` succeeds cleanly
    //     like `nux check` instead of crashing with `No such file or directory`.
    let mut unresolved_in_out = Vec::new();
    let unresolved_in_code = run(
        &os(&["ask", &media_dir_str, "--inputs", "compass", "--json"]),
        &mut unresolved_in_out,
    );
    assert_eq!(
        unresolved_in_code,
        CLEAN,
        "unresolved stand-in --inputs failed: {}",
        String::from_utf8_lossy(&unresolved_in_out)
    );
    let mut unresolved_stage_out = Vec::new();
    let unresolved_stage_code = run(
        &os(&["ask", &media_dir_str, "--inputs", "stage", "--json"]),
        &mut unresolved_stage_out,
    );
    assert_eq!(
        unresolved_stage_code,
        CLEAN,
        "unresolved stand-in scene3d --inputs failed: {}",
        String::from_utf8_lossy(&unresolved_stage_out)
    );
    let unresolved_stage_json: serde_json::Value =
        serde_json::from_slice(&unresolved_stage_out).expect("unresolved stage json");
    assert_eq!(
        unresolved_stage_json["diagnostics"]["entityCount"].as_u64(),
        Some(0),
        "unresolved model3d should defer scene3d spawn cleanly: {unresolved_stage_json}"
    );

    // 1c. With `media.lock` pointing to an unmaterialized `.nuxie/media/<hash>.glb`,
    //     `nux ask` still falls back cleanly to the stand-in (matching `nux check`).
    let glb_bytes = minimal_glb_with_material_and_animation();
    let glb_hash = nux_bundle_verify::sha256_hex(&glb_bytes);
    let glb_chosen = format!("sha256:{glb_hash}");
    let glb_rel = format!(".nuxie/media/{glb_hash}.glb");
    let lock_json = serde_json::json!({
        "schema": "nuxie.media-lock.v1",
        "entries": {
            recipe.as_str(): {
                "chosen": glb_chosen,
                "made": [glb_chosen],
                "contentType": "model/gltf-binary"
            }
        }
    })
    .to_string();
    fs::write(media_dir.join("media.lock"), &lock_json).expect("write media.lock");

    let mut unmat_out = Vec::new();
    let unmat_code = run(
        &os(&["ask", &media_dir_str, "--bounds", "compass", "--viewport", "390x844", "--json"]),
        &mut unmat_out,
    );
    assert_eq!(
        unmat_code,
        CLEAN,
        "unmaterialized media.lock --bounds failed: {}",
        String::from_utf8_lossy(&unmat_out)
    );

    // 1d. Materialize `.nuxie/media/<hash>.glb`: `--inputs`, `--bounds`, and `--eval`
    //     ALL succeed AND load the real `.glb` into `nux-engine` (verified via `scene3d`
    //     spawning the model and reading its `"Float"` animation clip).
    let glb_full = media_dir.join(&glb_rel);
    fs::create_dir_all(glb_full.parent().expect("media parent")).expect("mkdir .nuxie/media");
    fs::write(&glb_full, &glb_bytes).expect("write .nuxie/media/<hash>.glb");

    let mut inputs_out = Vec::new();
    let inputs_code = run(
        &os(&["ask", &media_dir_str, "--inputs", "compass", "--at", "0,0.5,1.0", "--json"]),
        &mut inputs_out,
    );
    assert_eq!(
        inputs_code,
        CLEAN,
        "resolved media.lock --inputs failed: {}",
        String::from_utf8_lossy(&inputs_out)
    );
    let inputs_json: serde_json::Value = serde_json::from_slice(&inputs_out).expect("inputs json");
    assert_eq!(inputs_json["kind"], "model3d");
    let samples = inputs_json["samples"].as_array().expect("samples");
    assert_eq!(samples.len(), 3);
    assert!((samples[0]["values"]["yaw"].as_f64().unwrap() - 20.0).abs() < 0.5, "got {inputs_json}");
    assert!((samples[1]["values"]["yaw"].as_f64().unwrap() - 50.0).abs() < 1.5, "got {inputs_json}");
    assert!((samples[2]["values"]["yaw"].as_f64().unwrap() - 80.0).abs() < 1.5, "got {inputs_json}");

    let mut bounds_out = Vec::new();
    let bounds_code = run(
        &os(&["ask", &media_dir_str, "--bounds", "compass", "--viewport", "390x844", "--json"]),
        &mut bounds_out,
    );
    assert_eq!(
        bounds_code,
        CLEAN,
        "resolved media.lock --bounds failed: {}",
        String::from_utf8_lossy(&bounds_out)
    );
    let bounds_json: serde_json::Value = serde_json::from_slice(&bounds_out).expect("bounds json");
    assert!((bounds_json["width"].as_f64().unwrap() - 180.0).abs() < 0.5, "got {bounds_json}");
    assert!((bounds_json["height"].as_f64().unwrap() - 180.0).abs() < 0.5, "got {bounds_json}");
    assert!((bounds_json["inside"].as_f64().unwrap() - 1.0).abs() < 1e-4, "got {bounds_json}");

    let mut eval_out = Vec::new();
    let eval_code = run(
        &os(&[
            "ask",
            &media_dir_str,
            "--eval",
            r#"{"scene3d":"stage","read":"inputs","readTexts":["clip_label"]}"#,
            "--viewport",
            "390x844",
        ]),
        &mut eval_out,
    );
    assert_eq!(
        eval_code,
        CLEAN,
        "resolved media.lock --eval failed: {}",
        String::from_utf8_lossy(&eval_out)
    );
    let eval_json: serde_json::Value = serde_json::from_slice(&eval_out).expect("eval json");
    assert_eq!(eval_json["kind"], "scene3d");
    assert_eq!(eval_json["values"]["hero"].as_str(), Some(glb_rel.as_str()));
    assert_eq!(
        eval_json["diagnostics"]["entityCount"].as_u64(),
        Some(1),
        "expected resolved .nuxie/media/<hash>.glb to spawn in scene3d: {eval_json}"
    );
    assert_eq!(
        eval_json["texts"]["clip_label"].as_str(),
        Some("Float"),
        "expected resolved GLB animation clip 'Float' to be readable in scene3d: {eval_json}"
    );

    // 1e. Materialized `media.lock` blob with valid GLB header + matching SHA-256 but
    //     corrupt glTF JSON must be refused rather than silently succeeding with an empty scene.
    let bad_json = b"{\"asset\":{\"version\":\"2.0\"},\"scenes\":[{\"nodes\":[999]}]}   ";
    let mut corrupt_glb = Vec::new();
    corrupt_glb.extend_from_slice(b"glTF");
    corrupt_glb.extend_from_slice(&2u32.to_le_bytes());
    corrupt_glb.extend_from_slice(&(20u32 + bad_json.len() as u32).to_le_bytes());
    corrupt_glb.extend_from_slice(&(bad_json.len() as u32).to_le_bytes());
    corrupt_glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    corrupt_glb.extend_from_slice(bad_json);
    let corrupt_hash = nux_bundle_verify::sha256_hex(&corrupt_glb);
    let corrupt_chosen = format!("sha256:{corrupt_hash}");
    let corrupt_rel = format!(".nuxie/media/{corrupt_hash}.glb");
    fs::write(media_dir.join(&corrupt_rel), &corrupt_glb).expect("write corrupt .glb");
    let corrupt_lock_json = serde_json::json!({
        "schema": "nuxie.media-lock.v1",
        "entries": {
            recipe.as_str(): {
                "chosen": corrupt_chosen,
                "made": [corrupt_chosen],
                "contentType": "model/gltf-binary"
            }
        }
    })
    .to_string();
    fs::write(media_dir.join("media.lock"), &corrupt_lock_json).expect("write corrupt media.lock");

    let mut corrupt_out = Vec::new();
    let corrupt_code = run(
        &os(&["ask", &media_dir_str, "--inputs", "stage", "--json"]),
        &mut corrupt_out,
    );
    let corrupt_text = String::from_utf8_lossy(&corrupt_out);
    assert_eq!(
        corrupt_code,
        REFUSED,
        "corrupt materialized GLB must be refused: {corrupt_text}"
    );
    assert!(
        corrupt_text.contains(&corrupt_rel) && corrupt_text.contains("invalid 3D model"),
        "expected invalid 3D model error naming `{corrupt_rel}`: {corrupt_text}"
    );

    // 2. Direct on-disk `media/<path>.glb` continues to work on `--inputs`, `--bounds`, and `--eval`.
    let direct_dir = base.join("direct-media-glb");
    fs::create_dir_all(direct_dir.join("media")).expect("mkdir direct media");
    fs::write(direct_dir.join("media/direct.glb"), &glb_bytes).expect("write direct.glb");
    fs::write(
        direct_dir.join("main.pr"),
        r#"use model3d from "nux/graphics"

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
      Page()

component Page
  view
    model3d "media/direct.glb" id="direct_model" width=150 height=150 yaw=30
"#,
    )
    .expect("write direct main.pr");

    let direct_dir_str = direct_dir.to_string_lossy().into_owned();
    let mut direct_out = Vec::new();
    let direct_code = run(
        &os(&["ask", &direct_dir_str, "--inputs", "direct_model", "--json"]),
        &mut direct_out,
    );
    assert_eq!(
        direct_code,
        CLEAN,
        "direct media/direct.glb --inputs failed: {}",
        String::from_utf8_lossy(&direct_out)
    );
    let direct_json: serde_json::Value = serde_json::from_slice(&direct_out).expect("direct json");
    assert_eq!(direct_json["kind"], "model3d");
    assert!((direct_json["values"]["yaw"].as_f64().unwrap() - 30.0).abs() < 0.5, "got {direct_json}");

    // 3. Truly missing `.glb` (neither on disk nor in `media.lock` / `.nuxie/media/`)
    //    returns REFUSED with a clear error naming the missing path.
    let missing_dir = base.join("missing-glb");
    fs::create_dir_all(&missing_dir).expect("mkdir missing");
    fs::write(
        missing_dir.join("main.pr"),
        r#"use model3d from "nux/graphics"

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
      Page()

component Page
  view
    model3d "media/missing.glb" id="missing_model" width=150 height=150
"#,
    )
    .expect("write missing main.pr");

    let missing_dir_str = missing_dir.to_string_lossy().into_owned();
    let mut missing_out = Vec::new();
    let missing_code = run(
        &os(&["ask", &missing_dir_str, "--inputs", "missing_model", "--json"]),
        &mut missing_out,
    );
    let missing_text = String::from_utf8_lossy(&missing_out);
    assert_eq!(missing_code, REFUSED, "missing GLB must be refused: {missing_text}");
    assert!(
        missing_text.contains("media/missing.glb"),
        "expected missing GLB error to name `media/missing.glb`: {missing_text}"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn primer_ask_applies_viewport_to_routes_created_by_presentationend() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-presentationend-viewport-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(
        dir.join("main.pr"),
        r#"routes nav
  splash "/"
  target "/target"

event client opened()

component App
  on opened
    start

  action start
    nav = push(nav, path("splash"))

  action go_target
    nav = replace(nav, path("target"))

  view
    for e in stack(nav) key=e.id
      if e.name == "splash"
        Splash()  presentation="cover" presentationend=go_target
      if e.name == "target"
        Target(presented=e.presented)  presentation="cover"

component Splash
  view
    box id="splash_box" width=50 height=50

component Target
  props
    presented: boolean
  view
    column
      if presented
        box id="viewport_box" width="env(width)" height="env(height)"
"#,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();
    let mut out = Vec::new();
    let code = run(
        &os(&[
            "ask",
            &dir_str,
            "--viewport",
            "420x700",
            "--bounds",
            "viewport_box",
            "--json",
        ]),
        &mut out,
    );
    assert_eq!(code, CLEAN, "ask failed: {}", String::from_utf8_lossy(&out));
    let json: serde_json::Value = serde_json::from_slice(&out).expect("valid json");
    let w = json["width"].as_f64().unwrap();
    let h = json["height"].as_f64().unwrap();
    assert!((w - 420.0).abs() < 0.5, "expected viewport width 420 on route pushed by presentationend, got {json}");
    assert!((h - 700.0).abs() < 0.5, "expected viewport height 700 on route pushed by presentationend, got {json}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn primer_ask_reconciles_native_page_switches_on_press_and_wake_settlement() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-page-switch-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");
    fs::write(
        dir.join("main.pr"),
        r#"routes nav
  home "/"
  splash "/splash"
  target "/target"

event client opened()

component App
  state armed = false

  on opened
    start

  task delayed_open  when armed  needs ui
    after(100ms, open_splash)

  action start
    nav = push(nav, path("home"))

  action open_splash
    nav = push(nav, path("splash"))

  action arm_wake
    armed = true

  action replace_with_target
    nav = replace(nav, path("target"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_splash, arm=arm_wake)  presentation="cover"
      if e.name == "splash"
        Splash()  presentation="cover" presentationend=replace_with_target
      if e.name == "target"
        Target(presented=e.presented)  presentation="cover"

component Home
  props
    go: action
    arm: action
  view
    column width="100%" height="100%" gap=12
      button id="go_btn" width=200 height=60 press=go
        text "Go"
      button id="arm_btn" width=200 height=60 press=arm
        text "Arm"

component Splash
  view
    column
      box id="splash_a" width=40 height=40
      box id="splash_b" width=40 height=40

component Target
  props
    presented: boolean
  view
    column
      if presented
        box id="target_box" width="env(width)" height="env(height)"
"#,
    )
    .expect("write main.pr");

    let dir_str = dir.to_string_lossy().into_owned();

    // 1. Tap path: tapping `go_btn` pushes native `splash`, whose `presentationend=` replaces it with `target`.
    let mut tap_out = Vec::new();
    let tap_code = run(
        &os(&[
            "ask",
            &dir_str,
            "--viewport",
            "410x690",
            "--eval",
            r#"{"element":"target_box","read":"bounds","steps":[{"tap":"go_btn"}]}"#,
            "--json",
        ]),
        &mut tap_out,
    );
    assert_eq!(tap_code, CLEAN, "tap page-switch ask failed: {}", String::from_utf8_lossy(&tap_out));
    let tap_json: serde_json::Value = serde_json::from_slice(&tap_out).expect("valid tap json");
    assert!((tap_json["width"].as_f64().unwrap() - 410.0).abs() < 0.5, "got {tap_json}");
    assert!((tap_json["height"].as_f64().unwrap() - 690.0).abs() < 0.5, "got {tap_json}");

    // 2. Wake path: tapping `arm_btn` then advancing 0.2s fires the 100ms task that pushes `splash` -> `target`.
    let mut wake_out = Vec::new();
    let wake_code = run(
        &os(&[
            "ask",
            &dir_str,
            "--viewport",
            "380x640",
            "--eval",
            r#"{"element":"target_box","read":"bounds","steps":[{"tap":"arm_btn"},{"wait":0.2}]}"#,
            "--json",
        ]),
        &mut wake_out,
    );
    assert_eq!(wake_code, CLEAN, "wake page-switch ask failed: {}", String::from_utf8_lossy(&wake_out));
    let wake_json: serde_json::Value = serde_json::from_slice(&wake_out).expect("valid wake json");
    assert!((wake_json["width"].as_f64().unwrap() - 380.0).abs() < 0.5, "got {wake_json}");
    assert!((wake_json["height"].as_f64().unwrap() - 640.0).abs() < 0.5, "got {wake_json}");

    let _ = fs::remove_dir_all(&dir);
}

fn synthetic_glb_with_triangles_and_size(
    triangles: usize,
    min_bin_bytes: usize,
    node_name: &str,
) -> Vec<u8> {
    assert!(triangles >= 1);
    let idx_count = triangles * 3;
    let mut bin = Vec::with_capacity((36 + idx_count).max(min_bin_bytes) + 4);
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let idx_offset = bin.len();
    for _ in 0..triangles {
        bin.extend_from_slice(&[0u8, 1u8, 2u8]);
    }
    if bin.len() < min_bin_bytes {
        bin.resize(min_bin_bytes, 0);
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{idx_offset},"byteLength":{idx_count}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}},{{"bufferView":1,"componentType":5121,"count":{idx_count},"type":"SCALAR"}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"nodes":[{{"name":"{node_name}","mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
}

#[test]
fn primer_ask_reports_non_blocking_glb_triangle_and_size_budget_warnings() {
    let dir = std::env::temp_dir().join(format!(
        "primer-ask-glb-budget-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("mkdir");

    // 1. Clean GLB (<= 40K tris, <= 10 MiB): 0 budget warnings in JSON & text.
    let clean_path = dir.join("clean.glb");
    fs::write(&clean_path, synthetic_glb_with_triangles_and_size(40_000, 0, "Clean"))
        .expect("write clean.glb");
    let mut clean_json_out = Vec::new();
    let clean_code = run(&os(&["ask", &clean_path.to_string_lossy(), "--json"]), &mut clean_json_out);
    assert_eq!(clean_code, CLEAN);
    let clean_json: serde_json::Value = serde_json::from_slice(&clean_json_out).expect("valid json");
    assert_eq!(clean_json["triangles"].as_u64(), Some(40_000));
    assert_eq!(clean_json["budget_warnings"].as_array().map(Vec::len), Some(0), "{clean_json}");

    let mut clean_text_out = Vec::new();
    let clean_text_code = run(&os(&["ask", &clean_path.to_string_lossy()]), &mut clean_text_out);
    assert_eq!(clean_text_code, CLEAN);
    let clean_text = String::from_utf8(clean_text_out).expect("utf8");
    assert!(!clean_text.contains("budget_warnings"), "clean GLB must not emit warnings:\n{clean_text}");

    // 2. Single GLB > 40K tris (45,000 tris): emits hero budget warning while exiting CLEAN.
    let hero_path = dir.join("hero_over.glb");
    fs::write(&hero_path, synthetic_glb_with_triangles_and_size(45_000, 0, "HeroOver"))
        .expect("write hero_over.glb");
    let mut hero_json_out = Vec::new();
    let hero_code = run(&os(&["ask", &hero_path.to_string_lossy(), "--json"]), &mut hero_json_out);
    assert_eq!(hero_code, CLEAN, "budget warnings must be non-blocking");
    let hero_json: serde_json::Value = serde_json::from_slice(&hero_json_out).expect("valid json");
    let hero_warnings = hero_json["budget_warnings"].as_array().expect("budget_warnings");
    assert_eq!(hero_warnings.len(), 1, "{hero_json}");
    assert_eq!(hero_warnings[0]["id"], "model3d.glb_triangles");
    assert_eq!(hero_warnings[0]["metric"], "triangles");
    assert_eq!(hero_warnings[0]["actual"].as_u64(), Some(45_000));
    assert_eq!(hero_warnings[0]["limit"].as_u64(), Some(40_000));

    let mut hero_text_out = Vec::new();
    let hero_text_code = run(&os(&["ask", &hero_path.to_string_lossy()]), &mut hero_text_out);
    assert_eq!(hero_text_code, CLEAN);
    let hero_text = String::from_utf8(hero_text_out).expect("utf8");
    assert!(hero_text.contains("warning model3d.glb_triangles"), "{hero_text}");
    assert!(hero_text.contains("45,000"), "{hero_text}");
    assert!(hero_text.contains("40,000"), "{hero_text}");

    // 3. Single GLB > 80K tris (85,000 tris): escalates to active scene budget warning.
    let scene_path = dir.join("scene_over.glb");
    fs::write(&scene_path, synthetic_glb_with_triangles_and_size(85_000, 0, "SceneOver"))
        .expect("write scene_over.glb");
    let mut scene_json_out = Vec::new();
    let scene_code = run(&os(&["ask", &scene_path.to_string_lossy(), "--json"]), &mut scene_json_out);
    assert_eq!(scene_code, CLEAN);
    let scene_json: serde_json::Value = serde_json::from_slice(&scene_json_out).expect("valid json");
    let scene_warnings = scene_json["budget_warnings"].as_array().expect("budget_warnings");
    assert_eq!(scene_warnings.len(), 1, "{scene_json}");
    assert_eq!(scene_warnings[0]["id"], "model3d.scene_triangles");
    assert_eq!(scene_warnings[0]["actual"].as_u64(), Some(85_000));
    assert_eq!(scene_warnings[0]["limit"].as_u64(), Some(80_000));

    // 4. Oversized > 10 MiB GLB (1 triangle): triggers file-size advisory cleanly.
    let big_path = dir.join("oversized.glb");
    let big_bytes = synthetic_glb_with_triangles_and_size(1, 10 * 1024 * 1024 + 4096, "Oversized");
    assert!(big_bytes.len() > 10 * 1024 * 1024);
    fs::write(&big_path, &big_bytes).expect("write oversized.glb");
    let mut big_json_out = Vec::new();
    let big_code = run(&os(&["ask", &big_path.to_string_lossy(), "--json"]), &mut big_json_out);
    assert_eq!(big_code, CLEAN);
    let big_json: serde_json::Value = serde_json::from_slice(&big_json_out).expect("valid json");
    let big_warnings = big_json["budget_warnings"].as_array().expect("budget_warnings");
    assert_eq!(big_warnings.len(), 1, "{big_json}");
    assert_eq!(big_warnings[0]["id"], "model3d.glb_size");
    assert_eq!(big_warnings[0]["metric"], "bytes");
    assert_eq!(big_warnings[0]["actual"].as_u64(), Some(big_bytes.len() as u64));
    assert_eq!(big_warnings[0]["limit"].as_u64(), Some(10 * 1024 * 1024));

    let mut big_text_out = Vec::new();
    let big_text_code = run(&os(&["ask", &big_path.to_string_lossy()]), &mut big_text_out);
    assert_eq!(big_text_code, CLEAN);
    let big_text = String::from_utf8(big_text_out).expect("utf8");
    assert!(big_text.contains("warning model3d.glb_size"), "{big_text}");
    assert!(big_text.contains("10 MiB"), "{big_text}");

    // 5. Folder mode (`nux ask <dir> --json`) stays CLEAN (non-blocking) and attaches
    //    each model's `budget_warnings` array cleanly.
    let mut dir_out = Vec::new();
    let dir_code = run(&os(&["ask", &dir.to_string_lossy(), "--json"]), &mut dir_out);
    assert_eq!(dir_code, CLEAN, "folder mode budget warnings must be non-blocking");
    let dir_json: serde_json::Value = serde_json::from_slice(&dir_out).expect("valid folder json");
    let models = dir_json["models"].as_array().expect("models array");
    assert_eq!(models.len(), 4, "{dir_json}");
    let by_path = |name: &str| {
        models
            .iter()
            .find(|m| m["path"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("missing {name} in {dir_json}"))
    };
    assert_eq!(by_path("clean.glb")["budget_warnings"].as_array().unwrap().len(), 0);
    assert_eq!(by_path("hero_over.glb")["budget_warnings"][0]["id"], "model3d.glb_triangles");
    assert_eq!(by_path("scene_over.glb")["budget_warnings"][0]["id"], "model3d.scene_triangles");
    assert_eq!(by_path("oversized.glb")["budget_warnings"][0]["id"], "model3d.glb_size");

    // 6. `nux explain` answers every GLB budget warning ID in both text and JSON,
    //    and lists them in `nux explain --json`.
    for id in [
        "model3d.glb_triangles",
        "model3d.scene_triangles",
        "model3d.glb_size",
    ] {
        let mut exp_text_out = Vec::new();
        let exp_text_code = run(&os(&["explain", id]), &mut exp_text_out);
        assert_eq!(
            exp_text_code,
            CLEAN,
            "`nux explain {id}` failed: {}",
            String::from_utf8_lossy(&exp_text_out)
        );
        let exp_text = String::from_utf8(exp_text_out).expect("utf8");
        assert!(exp_text.contains(id), "{exp_text}");

        let mut exp_json_out = Vec::new();
        let exp_json_code = run(&os(&["explain", id, "--json"]), &mut exp_json_out);
        assert_eq!(exp_json_code, CLEAN);
        let exp_json: serde_json::Value =
            serde_json::from_slice(&exp_json_out).expect("valid explain json");
        assert_eq!(exp_json["answers"][0]["kind"], "warning", "{exp_json}");
        assert_eq!(exp_json["answers"][0]["id"], id, "{exp_json}");
        assert!(exp_json["answers"][0]["rule"].as_str().is_some_and(|s| !s.is_empty()));
    }
    let mut explain_all_out = Vec::new();
    let explain_all_code = run(&os(&["explain", "--json"]), &mut explain_all_out);
    assert_eq!(explain_all_code, CLEAN);
    let explain_all: serde_json::Value =
        serde_json::from_slice(&explain_all_out).expect("valid explain --json");
    let listed_warnings = explain_all["warnings"].as_array().expect("warnings list");
    for id in [
        "model3d.glb_triangles",
        "model3d.scene_triangles",
        "model3d.glb_size",
    ] {
        assert!(
            listed_warnings.iter().any(|w| w["id"].as_str() == Some(id)),
            "expected `{id}` in `nux explain --json` warnings"
        );
    }
    let mut explain_text_all_out = Vec::new();
    let explain_text_all_code = run(&os(&["explain"]), &mut explain_text_all_out);
    assert_eq!(explain_text_all_code, CLEAN);
    let explain_text_all = String::from_utf8(explain_text_all_out).expect("utf8");
    for id in [
        "model3d.glb_triangles",
        "model3d.scene_triangles",
        "model3d.glb_size",
    ] {
        assert!(
            explain_text_all.contains(id),
            "expected `{id}` in plain-text `nux explain` listing"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
