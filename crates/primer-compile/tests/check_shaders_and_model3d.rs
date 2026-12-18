//! End-to-end compilation, typechecking, refusal diagnostics, and scene record
//! emission for declarative GPU shaders (`shader`, `shader-effect`,
//! `shader-paint`) and native 3D models (`model3d`) in `nux/graphics`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use primer_compile::{
    Asset, AssetKind, Header, check_in, compile_with_scene_components_in_file, compile_with_scene_in,
};
use primer_plan::SceneAsset;
use rive_compiler_core::{
    DecodedRuntimePropertyValue, decode_riv_file, property_symbol_for_key, type_symbol_for_key,
};

const HEADER: Header<'static> = Header { app: "app", experience: "shader-model3d-test", version: 1 };

const AURORA_WGSL: &str = r#"
struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// color default=#3399ff
    tint: vec4<f32>,
    /// bool default=true
    active: u32,
    offset: vec2<f32>,
};

@group(1) @binding(0) var<uniform> input: Inputs;
@group(1) @binding(1) var art: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let n = nux_noise2d(in.uv * 4.0 + input.offset + vec2<f32>(nux.time * input.speed, 0.0));
    let tex = textureSample(art, art_sampler, in.uv);
    let glow = select(0.25, 1.0, input.active != 0u);
    return vec4<f32>(mix(tex.rgb, input.tint.rgb, n * glow), 1.0);
}
"#;

const PEEL_WGSL: &str = r#"
struct Inputs {
    /// default=0.0 range=0..1
    progress: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(base.rgb * (1.0 - input.progress * 0.5), base.a);
}
"#;

const FOIL_WGSL: &str = r#"
struct Inputs {
    /// default=0.5 range=0..1
    shimmer: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

fn paint(p: NuxPaint) -> vec4<f32> {
    let band = 0.5 + 0.5 * sin(p.uv.x * 12.0 + nux.time);
    return vec4<f32>(band * input.shimmer, 0.7, 1.0, 1.0);
}
"#;

const ASSETS: &[Asset<'static>] = &[
    Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 256, height: 256 }, bytes: 1024 },
    Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: 4096 },
];

fn program_shell(view_body: &str) -> String {
    format!(
        r#"use shader, shader-effect, shader-paint, model3d from "nux/graphics"

theme
  accent = "light-dark(#2288cc, #cc8822)"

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
  state speed = 1.2
  state tear = 0.4
  state tilt = 12
  state active = true
  view
    column width=320 height=640
{view_body}
"#
    )
}

#[test]
fn compiles_declarative_shaders_effects_paints_and_model3d_with_zero_luau() {
    let main = program_shell(
        r#"      shader "shaders/aurora.wgsl" id="aurora" width=320 height=180 geometry="grid(24, 16)" feedback=true time-scale=1.5 speed=speed tint="accent" active=active offset="0.25, 0.75" art="assets/hero.png"
      column id="card" width=240 height=120
        shader-paint "shaders/foil.wgsl" opacity=0.9 shimmer=0.8
        text "Pro Tier"
      shader-effect "shaders/peel.wgsl" target="card" pad=32 geometry="grid(16, 16)" progress=tear
      model3d "assets/trophy.glb" id="trophy" width=200 height=200 yaw=30 pitch=tilt orbit="drag" auto-rotate=15 environment="warm" tone-mapping="aces"
"#,
    );

    let files = [
        ("main.pr", main.as_str()),
        ("shaders/aurora.wgsl", AURORA_WGSL),
        ("shaders/peel.wgsl", PEEL_WGSL),
        ("shaders/foil.wgsl", FOIL_WGSL),
    ];

    let (_, _, scene) = compile_with_scene_in(&files, ASSETS, &[], "main", &HEADER)
        .expect("declarative shaders + model3d must compile cleanly on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&files, ASSETS, &[], "main", &HEADER)
            .expect("declarative shaders + model3d must compile cleanly on file route");

    // Zero Luau scripts in SceneAsset list!
    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "Tier 1 declarative shaders and model3d must not emit Script assets"
    );
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/aurora.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/peel.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/foil.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Model3d { path: "assets/trophy.glb".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 256, height: 256 }));

    // Verify all emitted schema object records exist in the encoded .riv stream.
    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("decode emitted scene records");
    let type_names: Vec<String> = decoded
        .objects
        .iter()
        .filter_map(|obj| type_symbol_for_key(obj.type_key))
        .collect();
    for expected in [
        "ShaderDrawableBase",
        "ShaderEffectBase",
        "ShaderPaintBase",
        "ShaderInputFloatBase",
        "ShaderInputColorBase",
        "ShaderInputBoolBase",
        "ShaderInputVec2Base",
        "ShaderInputImageBase",
        "Model3dBase",
        "Model3dAssetBase",
        "ShaderAssetBase",
    ] {
        assert!(
            type_names.iter().any(|name| name == expected),
            "expected emitted record `{expected}`, got types: {type_names:?}"
        );
    }
}

#[test]
fn refuses_unknown_shader_input_range_violation_missing_paint_fn_and_wrong_model3d_asset() {
    // 1. Unknown shader input suggests declared uniform name (`speed`).
    let bad_unknown = program_shell(
        r#"      shader "shaders/aurora.wgsl" width=200 height=120 sped=0.5
"#,
    );
    let files1 = [("main.pr", bad_unknown.as_str()), ("shaders/aurora.wgsl", AURORA_WGSL)];
    let err = check_in(&files1, ASSETS, &[], "main").expect_err("unknown uniform must be refused");
    let text1 = err.text(&files1);
    assert!(text1.contains("speed"), "expected suggestion for `speed`, got:\n{text1}");

    // 2. Out-of-range literal refused against `/// range=0..3`.
    let bad_range = program_shell(
        r#"      shader "shaders/aurora.wgsl" width=200 height=120 speed=10
"#,
    );
    let files2 = [("main.pr", bad_range.as_str()), ("shaders/aurora.wgsl", AURORA_WGSL)];
    let err = check_in(&files2, ASSETS, &[], "main").expect_err("out-of-range uniform must be refused");
    let text2 = err.text(&files2);
    assert!(text2.contains("0..3"), "expected range diagnostic, got:\n{text2}");

    // 3. `shader-paint` referencing a `.wgsl` without `fn paint` is refused.
    let bad_paint = program_shell(
        r#"      box width=120 height=60
        shader-paint "shaders/aurora.wgsl"
"#,
    );
    let files3 = [("main.pr", bad_paint.as_str()), ("shaders/aurora.wgsl", AURORA_WGSL)];
    let err = check_in(&files3, ASSETS, &[], "main").expect_err("shader-paint without fn paint must be refused");
    let text3 = err.text(&files3);
    assert!(text3.contains("fn paint"), "expected missing fn paint diagnostic, got:\n{text3}");

    // 4. `model3d` passed a PNG instead of a `.glb` is refused.
    let bad_model = program_shell(
        r#"      model3d "assets/hero.png" width=120 height=120
"#,
    );
    let files4 = [("main.pr", bad_model.as_str())];
    let err = check_in(&files4, ASSETS, &[], "main").expect_err("non-glb model3d asset must be refused");
    let text4 = err.text(&files4);
    assert!(text4.contains(".glb"), "expected .glb asset diagnostic, got:\n{text4}");

    // 5. Conditional placement of `shader-effect` inside an `if` branch is refused.
    let cond_effect = program_shell(
        r#"      column width=200 height=200
        if active
          text "hello"
          shader-effect "shaders/peel.wgsl"
"#,
    );
    let files5 = [("main.pr", cond_effect.as_str()), ("shaders/peel.wgsl", PEEL_WGSL)];
    let err = check_in(&files5, ASSETS, &[], "main")
        .expect_err("conditional shader-effect placement must be refused");
    assert!(err.text(&files5).contains("enabled="), "got:\n{}", err.text(&files5));

    // 6. Duplicate `shader-effect` on the same owner is refused.
    let dup_effect = program_shell(
        r#"      column id="card" width=200 height=200
        shader-effect "shaders/peel.wgsl"
        text "hello"
      shader-effect "shaders/peel.wgsl" target="card"
"#,
    );
    let files6 = [("main.pr", dup_effect.as_str()), ("shaders/peel.wgsl", PEEL_WGSL)];
    let err = check_in(&files6, ASSETS, &[], "main")
        .expect_err("duplicate shader-effect on same owner must be refused");
    assert!(err.text(&files6).contains("already has a `shader-effect`"), "got:\n{}", err.text(&files6));
}

#[test]
fn compact_inputs_u32_above_i32_max_and_distinct_reactive_paint_opacity_emit_cleanly() {
    let compact_u32_wgsl = r#"
struct Inputs { seed: u32, }
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv.x, f32(input.seed & 255u) / 255.0, 0.0, 1.0);
}
"#;
    let src = program_shell(
        r#"      shader "shaders/u32.wgsl" width=100 height=100 seed=3000000000
      column width=120 height=60 opacity=tear
        shader-paint "shaders/foil.wgsl" opacity=speed
        text "VIP"
"#,
    );
    let assets = [
        Asset { path: "shaders/u32.wgsl", kind: AssetKind::Shader, bytes: 128 },
        Asset { path: "shaders/foil.wgsl", kind: AssetKind::Shader, bytes: 256 },
    ];
    let files = [
        ("main.pr", src.as_str()),
        ("shaders/u32.wgsl", compact_u32_wgsl),
        ("shaders/foil.wgsl", FOIL_WGSL),
    ];
    let checked = check_in(&files, &assets, &[], "main").expect("should check cleanly");
    let emitted = primer_compile::emit_for_host(&checked, &files, &HEADER).expect("distinct reactive keys must emit cleanly");
    // Both box `opacity` and `$shader-paint:opacity` must emit distinct targets without colliding.
    assert!(emitted.scene.assets.len() >= 2);
}

#[test]
fn namespaced_reactive_uniforms_between_effect_and_paint_and_geometry_and_text_target_checks() {
    let fx_wgsl = r#"
struct Inputs {
    /// default=0.2 range=0..1
    strength: f32,
};
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let base = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(base.rgb * (1.0 + input.strength), base.a);
}
"#;
    let paint_wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    strength: f32,
};
fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(p.uv, input.strength, 1.0);
}
"#;
    let grid_wgsl = r#"
struct Inputs {
    seed: i32,
};
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, f32(input.seed & 255) / 255.0, 1.0);
}
"#;
    let custom_wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32, @builtin(instance_index) iid: u32) -> NuxVert {
    var out: NuxVert;
    out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.uv = vec2<f32>(f32(vid), f32(iid));
    return out;
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
"#;

    // 1. Same element with BOTH `shader-effect` and `shader-paint` declaring reactive `strength`,
    //    plus order-independent `columns=` / `rows=` before `geometry="grid"`, plus `i32` uniform.
    let ok_src = program_shell(
        r#"      shader "shaders/grid.wgsl" width=160 height=120 columns=8 rows=6 geometry="grid" seed=-42
      shader "shaders/custom.wgsl" width=160 height=120 vertices=6 instances=128 geometry="custom"
      column id="card" width=240 height=120
        shader-paint "shaders/paint.wgsl" strength=speed
        shader-effect "shaders/fx.wgsl" strength=tear
        text "Combo" id="label"
"#,
    );
    let ok_files = [
        ("main.pr", ok_src.as_str()),
        ("shaders/fx.wgsl", fx_wgsl),
        ("shaders/paint.wgsl", paint_wgsl),
        ("shaders/grid.wgsl", grid_wgsl),
        ("shaders/custom.wgsl", custom_wgsl),
    ];
    let (plan, _, _) = compile_with_scene_in(&ok_files, ASSETS, &[], "main", &HEADER)
        .expect("coexisting shader-effect + shader-paint reactive `strength` and order-independent geometry must compile");
    let t = plan.tables();
    let has_i32_constant = t.constants.iter().any(|c| {
        c.property == 63042
            && matches!(c.value, primer_plan::EngineValue::Number(v) if (v - (-42.0)).abs() < 1e-6)
    });
    assert!(has_i32_constant, "fixed i32 `-42` must emit on property 63042 as schema-compatible Number(-42.0)");

    // 2. `vertices * instances > 1_000_000` is refused at compile time.
    let too_many = program_shell(
        r#"      shader "shaders/custom.wgsl" width=160 height=120 geometry="custom" vertices=2000 instances=1000
"#,
    );
    let too_many_files = [("main.pr", too_many.as_str()), ("shaders/custom.wgsl", custom_wgsl)];
    let err = check_in(&too_many_files, ASSETS, &[], "main")
        .expect_err("vertices * instances > 1_000_000 must be refused");
    assert!(err.text(&too_many_files).contains("1,000,000"), "got:\n{}", err.text(&too_many_files));

    // 3. `shader-paint target="label"` targeting a standalone `text` or multi-run `text` paragraph compiles cleanly.
    let text_paint = program_shell(
        r#"      text "Hello" id="label"
      shader-paint "shaders/paint.wgsl" target="label"
      text id="para"
        text "First "
        text "Second"
      shader-paint "shaders/paint.wgsl" target="para"
"#,
    );
    let text_paint_files = [("main.pr", text_paint.as_str()), ("shaders/paint.wgsl", paint_wgsl)];
    compile_with_scene_in(&text_paint_files, ASSETS, &[], "main", &HEADER)
        .expect("shader-paint targeting standalone text and text paragraph must compile");

    // 4. `shader-paint target="run_id"` targeting a child `text` run inside a paragraph is refused.
    let run_paint = program_shell(
        r#"      text id="para"
        text "First " id="run_a"
        text "Second"
      shader-paint "shaders/paint.wgsl" target="run_a"
"#,
    );
    let run_paint_files = [("main.pr", run_paint.as_str()), ("shaders/paint.wgsl", paint_wgsl)];
    let err = check_in(&run_paint_files, ASSETS, &[], "main")
        .expect_err("shader-paint targeting a child text run must be refused");
    assert!(err.text(&run_paint_files).contains("run"), "got:\n{}", err.text(&run_paint_files));
}

#[test]
fn svg_shader_paint_lowers_onto_emitted_shape_base_nodes() {
    let stroke_wgsl = r#"
struct Inputs {
    /// default=1.0 range=0..5
    speed: f32,
};

fn paint(p: NuxPaint) -> vec4<f32> {
    let wave = 0.5 + 0.5 * sin(p.stroke_uv.x * 12.0 - nux.time * input.speed);
    let edge = 1.0 - abs(p.stroke_uv.y * 2.0 - 1.0);
    return vec4<f32>(wave, edge, 1.0, 1.0);
}
"#;
    let collect_paint_parents = |file_bytes: &[u8]| -> Vec<String> {
        let decoded = decode_riv_file(file_bytes, &BTreeMap::new()).expect("decode riv");
        let mut current_board: Vec<(String, Option<u32>)> = Vec::new();
        let mut parents: Vec<String> = Vec::new();
        for obj in &decoded.objects {
            let ty = type_symbol_for_key(obj.type_key).unwrap_or_default();
            if ty == "ArtboardBase" {
                current_board.clear();
            }
            let parent_id = obj.properties.iter().find_map(|p| {
                let sym = property_symbol_for_key(p.key)?;
                if sym == "ComponentBase::parentIdPropertyKey" {
                    match p.value {
                        DecodedRuntimePropertyValue::Uint(id) => Some(id),
                        _ => None,
                    }
                } else {
                    None
                }
            });
            if ty == "ShaderPaintBase" {
                let pid = parent_id.expect("ShaderPaintBase must have parentId") as usize;
                parents.push(current_board[pid].0.clone());
            }
            current_board.push((ty, parent_id));
        }
        parents
    };

    // 1. Mixed SVG (stroked path + fill-only circle) with `p.stroke_uv` shader-paint:
    //    only the stroked path receives `ShaderPaintBase` so the fill-only circle never
    //    gets a synthesized stroke ribbon.
    let mixed_stroke_src = program_shell(
        r##"      svg id="wave" viewBox="0 0 120 60" width=120 height=60
        path d="M 8 30 Q 40 6 60 30 T 112 30" fill="none" stroke="#ffffff" stroke-width=6 stroke-linecap="round"
        circle cx=60 cy=30 r=10 fill="#ffffff"
      shader-paint "shaders/stroke.wgsl" target="wave" speed=speed opacity=tear
"##,
    );
    let mixed_stroke_files = [("main.pr", mixed_stroke_src.as_str()), ("shaders/stroke.wgsl", stroke_wgsl)];
    let (_, _, scene) = compile_with_scene_in(&mixed_stroke_files, ASSETS, &[], "main", &HEADER)
        .expect("svg stroke_uv shader-paint must compile cleanly on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&mixed_stroke_files, ASSETS, &[], "main", &HEADER)
            .expect("svg stroke_uv shader-paint must compile cleanly on file route");

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "svg shader-paint must not emit Script assets"
    );
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/stroke.wgsl".to_owned() }));
    assert_eq!(
        collect_paint_parents(&file_scene.file),
        vec!["ShapeBase".to_owned()],
        "stroke_uv shader-paint must attach only to the stroked ShapeBase, skipping the fill-only circle"
    );

    // 2. Same mixed SVG with a non-stroke_uv fill shader (`FOIL_WGSL`): both shapes receive `ShaderPaintBase`.
    let mixed_fill_src = program_shell(
        r##"      svg id="wave" viewBox="0 0 120 60" width=120 height=60
        path d="M 8 30 Q 40 6 60 30 T 112 30" fill="none" stroke="#ffffff" stroke-width=6 stroke-linecap="round"
        circle cx=60 cy=30 r=10 fill="#ffffff"
      shader-paint "shaders/foil.wgsl" target="wave" shimmer=tear
"##,
    );
    let mixed_fill_files = [("main.pr", mixed_fill_src.as_str()), ("shaders/foil.wgsl", FOIL_WGSL)];
    let (_, _, fill_file_scene) =
        compile_with_scene_components_in_file(&mixed_fill_files, ASSETS, &[], "main", &HEADER)
            .expect("svg fill shader-paint must compile cleanly");
    assert_eq!(
        collect_paint_parents(&fill_file_scene.file),
        vec!["ShapeBase".to_owned(), "ShapeBase".to_owned()],
        "non-stroke_uv shader-paint must attach to every emitted SVG ShapeBase"
    );

    // 3. Fill-only SVG with reactive `p.stroke_uv` shader-paint compiles cleanly on BOTH
    //    command route and file route without emitting orphaned bindings or synthesized strokes.
    let fill_only_src = program_shell(
        r##"      svg id="dot" viewBox="0 0 24 24" width=24 height=24
        circle cx=12 cy=12 r=8 fill="#ffffff"
      shader-paint "shaders/stroke.wgsl" target="dot" speed=speed opacity=tear
"##,
    );
    let fill_only_files = [("main.pr", fill_only_src.as_str()), ("shaders/stroke.wgsl", stroke_wgsl)];
    compile_with_scene_in(&fill_only_files, ASSETS, &[], "main", &HEADER)
        .expect("fill-only svg with reactive stroke_uv shader-paint must compile cleanly on command route");
    let (_, _, fill_only_file_scene) =
        compile_with_scene_components_in_file(&fill_only_files, ASSETS, &[], "main", &HEADER)
            .expect("fill-only svg with stroke_uv shader-paint must compile cleanly on file route");
    assert!(
        collect_paint_parents(&fill_only_file_scene.file).is_empty(),
        "fill-only svg must not receive synthesized stroke_uv ShaderPaintBase"
    );

    // 3b. Fill-only SVG whose paint shader only mentions `stroke_uv` in a block comment or local variable
    //     is still classified as a fill paint and attaches to the fill-only ShapeBase.
    let decoy_stroke_wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    shimmer: f32,
};

fn paint(p: NuxPaint) -> vec4<f32> {
    /* p.stroke_uv is not read here */
    let stroke_uv = p.uv;
    return vec4<f32>(stroke_uv.x, stroke_uv.y, input.shimmer, 1.0);
}
"#;
    let decoy_src = program_shell(
        r##"      svg id="dot" viewBox="0 0 24 24" width=24 height=24
        circle cx=12 cy=12 r=8 fill="#ffffff"
      shader-paint "shaders/decoy.wgsl" target="dot" shimmer=tear
"##,
    );
    let decoy_files = [("main.pr", decoy_src.as_str()), ("shaders/decoy.wgsl", decoy_stroke_wgsl)];
    compile_with_scene_in(&decoy_files, ASSETS, &[], "main", &HEADER)
        .expect("fill-only svg with comment/local stroke_uv decoy must compile on command route");
    let (_, _, decoy_file_scene) =
        compile_with_scene_components_in_file(&decoy_files, ASSETS, &[], "main", &HEADER)
            .expect("fill-only svg with comment/local stroke_uv decoy must compile on file route");
    assert_eq!(
        collect_paint_parents(&decoy_file_scene.file),
        vec!["ShapeBase".to_owned()],
        "comment or local variable named stroke_uv must not suppress fill-only SVG ShaderPaintBase"
    );

    // 4. Zero-shape `<svg>` falls back cleanly without panicking.
    let empty_svg_src = program_shell(
        r#"      svg id="empty_icon" viewBox="0 0 24 24" width=24 height=24
        path d="M 0 0 L 10 10" fill="none" stroke="none"
      shader-paint "shaders/stroke.wgsl" target="empty_icon" speed=speed
"#,
    );
    let empty_files = [("main.pr", empty_svg_src.as_str()), ("shaders/stroke.wgsl", stroke_wgsl)];
    compile_with_scene_in(&empty_files, ASSETS, &[], "main", &HEADER)
        .expect("zero-shape svg shader-paint must fall back cleanly");

    // 5. Nesting `shader-paint` directly inside `<svg>` is cleanly refused (`svg.tag`).
    let nested_src = program_shell(
        r##"      svg id="wave" viewBox="0 0 120 60" width=120 height=60
        shader-paint "shaders/stroke.wgsl"
        path d="M 8 30 L 112 30" fill="none" stroke="#ffffff" stroke-width=6
"##,
    );
    let nested_files = [("main.pr", nested_src.as_str()), ("shaders/stroke.wgsl", stroke_wgsl)];
    let err = check_in(&nested_files, ASSETS, &[], "main")
        .expect_err("nesting shader-paint directly inside svg must be refused");
    assert!(err.text(&nested_files).contains("shader-paint"), "got:\n{}", err.text(&nested_files));
}

#[test]
fn svg_trim_attributes_emit_trim_path_base_under_stroke_and_support_keyframes() {
    // 1. Static `trim-start`, `trim-end`, `trim-offset` (unitless and percent) across SVG stroked parts.
    let static_src = program_shell(
        r##"      svg id="trimmed" viewBox="0 0 100 100" width=100 height=100
        path d="M 10 20 L 90 20" fill="none" stroke="#ffffff" stroke-width=4 trim-start=0.1 trim-end="75%" trim-offset=-0.25
        circle cx=50 cy=60 r=20 fill="none" stroke="#38bdf8" stroke-width=3 trim-end=0.5
        rect x=10 y=10 width=20 height=20 fill="none" stroke="#f472b6" stroke-width=2 trim-start="20%"
        line x1=0 y1=90 x2=100 y2=90 stroke="#22c55e" stroke-width=2 trim-offset=0.5
        polyline points="0,0 50,10 100,0" fill="none" stroke="#facc15" stroke-width=2 trim-end=0.6
        polygon points="10,10 30,10 20,30" fill="none" stroke="#a855f7" stroke-width=2 trim-start=0.25 trim-end=0.75
        ellipse cx=50 cy=50 rx=15 ry=10 fill="none" stroke="#fb923c" stroke-width=2 trim-end="50%"
"##,
    );
    let static_files = [("main.pr", static_src.as_str())];
    let (plan, _, _) = compile_with_scene_in(&static_files, ASSETS, &[], "main", &HEADER)
        .expect("static svg trim attributes must compile on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&static_files, ASSETS, &[], "main", &HEADER)
            .expect("static svg trim attributes must compile on file route");

    // Inspect emitted TrimPathBase records in the file route.
    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("decode file");
    let mut current_board: Vec<(String, Option<u32>)> = Vec::new();
    let mut trim_records: Vec<(f32, f32, f32)> = Vec::new();
    let mut trim_type_key: Option<u16> = None;
    for obj in &decoded.objects {
        let ty = type_symbol_for_key(obj.type_key).unwrap_or_default();
        if ty == "ArtboardBase" {
            current_board.clear();
        }
        let parent_id = obj.properties.iter().find_map(|p| {
            let sym = property_symbol_for_key(p.key)?;
            if sym == "ComponentBase::parentIdPropertyKey" {
                match p.value {
                    DecodedRuntimePropertyValue::Uint(id) => Some(id),
                    _ => None,
                }
            } else {
                None
            }
        });
        if ty == "TrimPathBase" {
            trim_type_key = Some(obj.type_key);
            let pid = parent_id.expect("TrimPathBase parentId") as usize;
            assert_eq!(current_board[pid].0, "StrokeBase", "TrimPathBase must sit under StrokeBase");
            let grand_id = current_board[pid].1.expect("StrokeBase parentId") as usize;
            assert_eq!(current_board[grand_id].0, "ShapeBase", "StrokeBase must sit under ShapeBase");
            let get_f32 = |sym_name: &str| {
                obj.properties.iter().find_map(|p| {
                    let sym = property_symbol_for_key(p.key)?;
                    if sym == sym_name {
                        match p.value {
                            DecodedRuntimePropertyValue::Double(v) => Some(v),
                            _ => None,
                        }
                    } else {
                        None
                    }
                })
            };
            let mode = obj.properties.iter().find_map(|p| {
                let sym = property_symbol_for_key(p.key)?;
                if sym == "TrimPathBase::modeValuePropertyKey" {
                    match p.value {
                        DecodedRuntimePropertyValue::Uint(v) => Some(v),
                        _ => None,
                    }
                } else {
                    None
                }
            });
            assert_eq!(mode, Some(1), "TrimPathBase mode must be Sequential (1)");
            trim_records.push((
                get_f32("TrimPathBase::startPropertyKey").expect("start"),
                get_f32("TrimPathBase::endPropertyKey").expect("end"),
                get_f32("TrimPathBase::offsetPropertyKey").expect("offset"),
            ));
        }
        current_board.push((ty, parent_id));
    }
    assert_eq!(trim_records.len(), 7, "all 7 stroked SVG parts must emit TrimPathBase");
    // Check that the path's exact (0.1, 0.75, -0.25) record is present.
    assert!(
        trim_records.iter().any(|&(s, e, o)| (s - 0.1).abs() < 1e-5 && (e - 0.75).abs() < 1e-5 && (o + 0.25).abs() < 1e-5),
        "expected path trim (0.1, 0.75, -0.25) in {trim_records:?}"
    );
    // Also verify command-made plan emitted TrimPathBase objects.
    let trim_type = trim_type_key.expect("TrimPathBase type key");
    let cmd_trim_count = plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| obj.kind == trim_type)
        .count();
    assert_eq!(cmd_trim_count, 7, "command route must also emit 7 TrimPathBase objects");

    // 2. Keyed `trim-end` in `keyframes` compiles cleanly and emits TrimPathBase even when not authored statically.
    let anim_src = r##"routes nav
  home "/"

event client started()

keyframes draw_on
  from
    trim-end=0
  to
    trim-end=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column width=200 height=100
      svg id="route" viewBox="0 0 100 40" width=100 height=40
        path id="line" d="M 10 20 L 90 20" fill="none" stroke="#ffffff" stroke-width=4 animation="draw_on 1s linear"
"##;
    let anim_files = [("main.pr", anim_src)];
    let (anim_plan, _, _) = compile_with_scene_in(&anim_files, ASSETS, &[], "main", &HEADER)
        .expect("keyed trim-end animation must compile");
    let anim_trim_count = anim_plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| obj.kind == trim_type)
        .count();
    assert_eq!(anim_trim_count, 1, "keyed trim-end must emit TrimPathBase");

    // 3. Out-of-range `trim-end` (> 1) is refused cleanly (`svg.value`).
    let bad_src = program_shell(
        r##"      svg id="bad" viewBox="0 0 100 40" width=100 height=40
        path d="M 10 20 L 90 20" fill="none" stroke="#ffffff" stroke-width=4 trim-end=1.5
"##,
    );
    let bad_files = [("main.pr", bad_src.as_str())];
    let err = check_in(&bad_files, ASSETS, &[], "main")
        .expect_err("trim-end > 1 must be refused");
    assert_eq!(err.refusals.first().map(|r| r.id), Some("svg.value"));

    // 4. Static dashes combined with `trim-end` emit runtime `DashPathBase` + `TrimPathBase`
    //    (not baked `stroke_contours`) so trim-then-dash matches keyed dashes, AND
    //    overshooting cubic-bezier easing on `trim-end` is clamped to `[0, 1]`.
    let overshoot_src = r##"routes nav
  home "/"

event client started()

keyframes overshoot_trim
  from
    trim-end=0.7
  to
    trim-end=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column width=200 height=100
      svg id="dashed_trim" viewBox="0 0 100 40" width=100 height=40
        path id="line" d="M 0 20 L 100 20" fill="none" stroke="#ffffff" stroke-width=4 stroke-dasharray="10 90" trim-start=0.6 trim-end=0.7 animation="overshoot_trim 1s cubic-bezier(0.2, 1.8, 0.4, 1.8)"
"##;
    let overshoot_files = [("main.pr", overshoot_src)];
    let (_, _, overshoot_scene) =
        compile_with_scene_components_in_file(&overshoot_files, ASSETS, &[], "main", &HEADER)
            .expect("static dash + overshoot trim animation must compile on file route");
    let decoded = decode_riv_file(&overshoot_scene.file, &BTreeMap::new()).expect("decode riv");
    let mut saw_dash_path = false;
    let mut saw_trim_path = false;
    let mut max_keyframe_double = 0.0f64;
    for obj in &decoded.objects {
        let ty = type_symbol_for_key(obj.type_key).unwrap_or_default();
        if ty == "DashPathBase" {
            saw_dash_path = true;
        }
        if ty == "TrimPathBase" {
            saw_trim_path = true;
        }
        if ty == "KeyFrameDoubleBase" {
            for prop in &obj.properties {
                if property_symbol_for_key(prop.key).as_deref() == Some("KeyFrameDoubleBase::valuePropertyKey")
                    && let DecodedRuntimePropertyValue::Double(v) = prop.value
                {
                    max_keyframe_double = max_keyframe_double.max(f64::from(v));
                }
            }
        }
    }
    assert!(saw_dash_path, "static dash + trim must emit runtime DashPathBase");
    assert!(saw_trim_path, "static dash + trim must emit TrimPathBase");
    assert!(
        max_keyframe_double <= 1.0 + 1e-5,
        "overshooting cubic-bezier on trim-end must stay clamped to <= 1.0, saw {max_keyframe_double}"
    );
}

#[test]
fn shader_depth_attribute_literal_and_reactive_compiles_and_emits_property_63019() {
    let cube_wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> NuxVert {
    var out: NuxVert;
    let x = f32(vid % 3u) * 0.5 - 0.5;
    let y = f32((vid / 3u) % 3u) * 0.5 - 0.5;
    let z = f32(vid) / 36.0;
    out.pos = vec4<f32>(x, y, z, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.75, 1.0);
}
"#;

    let src = program_shell(
        r#"      shader "shaders/cube.wgsl" id="cube_fixed" width=240 height=240 geometry="custom" vertices=36 depth=true
      shader "shaders/cube.wgsl" id="cube_reactive" width=240 height=240 geometry="custom" vertices=36 depth=active
"#,
    );
    let files = [("main.pr", src.as_str()), ("shaders/cube.wgsl", cube_wgsl)];

    let (plan, _, scene) = compile_with_scene_in(&files, ASSETS, &[], "main", &HEADER)
        .expect("shader with literal depth=true and reactive depth=active must compile on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&files, ASSETS, &[], "main", &HEADER)
            .expect("shader with depth=true must compile on file route");

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "depth-tested custom shader must not emit Script assets"
    );

    // Command route: fixed `depth=true` emits as a constant on property 63019, and reactive
    // `depth=active` emits as a live binding on property 63019.
    let tables = plan.tables();
    assert!(
        tables.constants.iter().any(|c| {
            c.property == 63019 && matches!(c.value, primer_plan::EngineValue::Bool(true))
        }),
        "fixed depth=true must emit constant Bool(true) on property 63019"
    );
    assert!(
        tables.bindings.iter().any(|b| tables.string(b.key) == Some("depth")),
        "reactive depth=active must emit a `depth` binding"
    );

    // File route: decoded .riv contains ShaderDrawableBase::depthPropertyKey = Bool(true).
    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("decode riv");
    let has_depth_true = decoded.objects.iter().any(|obj| {
        type_symbol_for_key(obj.type_key).as_deref() == Some("ShaderDrawableBase")
            && obj.properties.iter().any(|p| {
                property_symbol_for_key(p.key).as_deref()
                    == Some("ShaderDrawableBase::depthPropertyKey")
                    && matches!(p.value, DecodedRuntimePropertyValue::Bool(true))
            })
    });
    assert!(
        has_depth_true,
        "decoded .riv must include ShaderDrawableBase::depthPropertyKey = Bool(true)"
    );

    // Non-boolean `depth="yes"` is refused cleanly.
    let bad_src = program_shell(
        r#"      shader "shaders/cube.wgsl" id="bad" width=240 height=240 geometry="custom" vertices=36 depth="yes"
"#,
    );
    let bad_files = [("main.pr", bad_src.as_str()), ("shaders/cube.wgsl", cube_wgsl)];
    let err = check_in(&bad_files, ASSETS, &[], "main")
        .expect_err("non-boolean depth attribute must be refused");
    assert!(err.text(&bad_files).contains("bool"), "got:\n{}", err.text(&bad_files));

    // Existing shaders declaring a `depth` uniform in `struct Inputs` keep `depth=...` bound
    // to their uniform, and can opt into hardware depth testing unambiguously via `depth-buffer=true`.
    let parallax_wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..2
    depth: f32,
};

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, input.depth * 0.5, 1.0);
}
"#;
    let parallax_src = program_shell(
        r#"      shader "shaders/parallax.wgsl" id="parallax" width=240 height=160 depth=0.5 depth-buffer=true
"#,
    );
    let parallax_files = [
        ("main.pr", parallax_src.as_str()),
        ("shaders/parallax.wgsl", parallax_wgsl),
    ];
    let (p_plan, _, _) = compile_with_scene_in(&parallax_files, ASSETS, &[], "main", &HEADER)
        .expect("shader with `depth: f32` input and `depth-buffer=true` must compile cleanly");
    let p_tables = p_plan.tables();
    assert!(
        p_tables.constants.iter().any(|c| {
            c.property == 63030
                && matches!(c.value, primer_plan::EngineValue::Number(v) if (v - 0.5).abs() < 1e-6)
        }),
        "`depth=0.5` must bind to ShaderInputFloatBase::valuePropertyKey (63030)"
    );
    assert!(
        p_tables.constants.iter().any(|c| {
            c.property == 63019 && matches!(c.value, primer_plan::EngineValue::Bool(true))
        }),
        "`depth-buffer=true` must emit Bool(true) on ShaderDrawableBase::depthPropertyKey (63019)"
    );
}

#[test]
fn model3d_tier2_environments_shadow_and_per_pass_feedback_shader_compile() {
    let feedback_sim_wgsl = r#"
struct Inputs {
    /// default=0.95 range=0.8..0.999
    decay: f32,
};

/// @pass sim reads=sim.prev
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    let prev = textureSample(sim_prev, sim_prev_sampler, in.uv);
    return vec4<f32>(prev.rgb * input.decay, 1.0);
}

/// @pass display reads=sim
@fragment
fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim, sim_sampler, in.uv);
}
"#;

    let src = program_shell(
        r#"      shader "shaders/trail.wgsl" id="trail" width=240 height=160 decay=0.96
      model3d "assets/trophy.glb" id="sunset_fixed" width=200 height=200 environment="sunset" shadow=true
      model3d "assets/trophy.glb" id="neon_reactive" width=200 height=200 environment="neon" shadow=active
"#,
    );
    let files = [("main.pr", src.as_str()), ("shaders/trail.wgsl", feedback_sim_wgsl)];

    let (plan, _, scene) = compile_with_scene_in(&files, ASSETS, &[], "main", &HEADER)
        .expect("Tier 2 model3d presets/shadow and per-pass feedback shader must compile on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&files, ASSETS, &[], "main", &HEADER)
            .expect("Tier 2 model3d presets/shadow and per-pass feedback shader must compile on file route");

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "Tier 2 features must emit zero Luau scripts"
    );

    let tables = plan.tables();
    assert!(
        tables.constants.iter().any(|c| {
            c.property == 63067 && matches!(c.value, primer_plan::EngineValue::Unsigned(4))
        }),
        "environment=\"sunset\" must emit Uint(4) on property 63067"
    );
    assert!(
        tables.constants.iter().any(|c| {
            c.property == 63067 && matches!(c.value, primer_plan::EngineValue::Unsigned(5))
        }),
        "environment=\"neon\" must emit Uint(5) on property 63067"
    );
    assert!(
        tables.constants.iter().any(|c| {
            c.property == 63073 && matches!(c.value, primer_plan::EngineValue::Bool(true))
        }),
        "literal shadow=true must emit Bool(true) on property 63073"
    );
    assert!(
        tables.bindings.iter().any(|b| tables.string(b.key) == Some("shadow")),
        "reactive shadow=active must emit a `shadow` binding"
    );

    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("decode riv");
    let mut saw_sunset = false;
    let mut saw_neon = false;
    let mut saw_shadow_true = false;
    for obj in &decoded.objects {
        if type_symbol_for_key(obj.type_key).as_deref() != Some("Model3dBase") {
            continue;
        }
        for p in &obj.properties {
            match (property_symbol_for_key(p.key).as_deref(), &p.value) {
                (Some("Model3dBase::environmentPresetPropertyKey"), DecodedRuntimePropertyValue::Uint(4)) => {
                    saw_sunset = true;
                }
                (Some("Model3dBase::environmentPresetPropertyKey"), DecodedRuntimePropertyValue::Uint(5)) => {
                    saw_neon = true;
                }
                (Some("Model3dBase::shadowPropertyKey"), DecodedRuntimePropertyValue::Bool(true)) => {
                    saw_shadow_true = true;
                }
                _ => {}
            }
        }
    }
    assert!(saw_sunset, "decoded .riv must include Model3dBase environment=sunset (4)");
    assert!(saw_neon, "decoded .riv must include Model3dBase environment=neon (5)");
    assert!(saw_shadow_true, "decoded .riv must include Model3dBase shadow=true");

    // Non-bool `shadow="yes"` and unknown `environment="mars"` are refused with helpful messages.
    let bad_shadow = program_shell(
        r#"      model3d "assets/trophy.glb" width=200 height=200 shadow="yes"
"#,
    );
    let bad_shadow_files = [("main.pr", bad_shadow.as_str())];
    let err_s = check_in(&bad_shadow_files, ASSETS, &[], "main")
        .expect_err("non-bool shadow must be refused");
    assert!(err_s.text(&bad_shadow_files).contains("bool"), "got:\n{}", err_s.text(&bad_shadow_files));

    let bad_env = program_shell(
        r#"      model3d "assets/trophy.glb" width=200 height=200 environment="mars"
"#,
    );
    let bad_env_files = [("main.pr", bad_env.as_str())];
    let err_e = check_in(&bad_env_files, ASSETS, &[], "main")
        .expect_err("unknown environment must be refused");
    let err_e_text = err_e.text(&bad_env_files);
    assert!(
        err_e_text.contains("sunset") && err_e_text.contains("neon"),
        "environment error should list sunset and neon, got:\n{err_e_text}"
    );
}

const DISSOLVE_MATERIAL_WGSL: &str = r#"
/// @hook material3d
struct Inputs {
    /// default=0.0 range=0..1
    dissolve: f32,
    /// color default=#ff6600
    edge_color: vec4<f32>,
}

fn vs_material(in: NuxVert3d) -> NuxVert3d {
    return in;
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(in);
    mat.roughness = input.dissolve;
    mat.emissive = input.edge_color.rgb;
    return mat;
}
"#;

const ARENA_SCENE3D_LUAU: &str = r#"
type Inputs = {
    speed: Input<number>,
    turbo: Input<boolean>,
    title: Input<string>,
    accent_col: Input<Color>,
    burst: Input<Trigger>,
    decal: Input<Image>,
    backdrop: Input<Video>,
    car: Input<Model3d>,
    hull_mat: Input<Material3d>,
}

type Events = {
    ready: Event,
    scored: Event<number>,
    boost_changed: Event<boolean>,
    selected: Event<string>,
    idle: Event,
}

return function(scene: Scene3D<Inputs, Events>)
    local trophy = scene:model("assets/trophy.glb")
    local fx_mat = scene:material("shaders/dissolve.wgsl")
    local tex = scene:image("assets/hero.png")
    fx_mat:set("dissolve", 0.35)
    fx_mat:set("edge_color", Color.rgb(255, 102, 0))
    scene:emit("ready")
    scene:emit("scored", 10)
    scene:emit("boost_changed", true)
    scene:emit("selected", "car")
    return {}
end
"#;

#[test]
fn compiles_scene3d_with_inputs_events_material3d_nested_effect_and_emits_schema_records() {
    let main = r#"use scene3d, shader-effect from "nux/graphics"

theme
  accent = "light-dark(#2288cc, #cc8822)"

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
  state speed = 1.5
  state env_name = "neon"
  state exp = 1.2
  state is_paused = false
  state pulse = 0
  state score = 0
  state boosted = false
  state picked = ""
  state is_ready = false

  action mark_ready
    is_ready = true
  action add_score(points: number)
    score = score + points
  action set_boosted(on: boolean)
    boosted = on
  action set_picked(name: string)
    picked = name

  view
    column width=360 height=480
      scene3d "scripts/arena.luau" id="arena" width=360 height=300 label="3D Arena" paused=is_paused time-scale=1.5 environment=env_name exposure=exp tone-mapping="aces" shadow="directional" resolution-scale=1.25 reduce-motion="pause" speed=speed turbo=true title="Track 1" accent_col="accent" burst=pulse decal="assets/hero.png" backdrop="assets/clip.mp4" car="assets/car.glb" hull_mat="shaders/dissolve.wgsl" ready=mark_ready scored=add_score boost_changed=set_boosted selected=set_picked
        shader-effect "shaders/peel.wgsl" progress=0.25
"#;

    let assets = [
        Asset { path: "assets/car.glb", kind: AssetKind::Model3d, bytes: 8192 },
        Asset { path: "assets/clip.mp4", kind: AssetKind::Video { width: 640, height: 360 }, bytes: 16384 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 256, height: 256 }, bytes: 1024 },
        Asset { path: "assets/trophy.glb", kind: AssetKind::Model3d, bytes: 4096 },
    ];
    let files = [
        ("main.pr", main),
        ("scripts/arena.luau", ARENA_SCENE3D_LUAU),
        ("shaders/dissolve.wgsl", DISSOLVE_MATERIAL_WGSL),
        ("shaders/peel.wgsl", PEEL_WGSL),
    ];

    let (plan, _, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .expect("scene3d must compile cleanly on command route");
    let (_, _, file_scene) =
        compile_with_scene_components_in_file(&files, &assets, &[], "main", &HEADER)
            .expect("scene3d must compile cleanly on file route");

    // Verify all referenced script, model, material, effect, image, and video assets are registered.
    assert!(scene.assets.contains(&SceneAsset::Script { path: "scripts/arena.luau".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Model3d { path: "assets/trophy.glb".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Model3d { path: "assets/car.glb".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/dissolve.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/peel.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Picture { path: "assets/hero.png".to_owned(), width: 256, height: 256 }));
    assert!(scene.assets.contains(&SceneAsset::Video { path: "assets/clip.mp4".to_owned(), width: 640, height: 360 }));

    // Verify reactive bindings and outbound event handlers in the compiled plan.
    let tables = plan.tables();
    for expected_key in ["environment", "exposure", "paused", "speed", "accent_col", "burst"] {
        assert!(
            tables.bindings.iter().any(|b| tables.string(b.key) == Some(expected_key)),
            "expected reactive binding `{expected_key}` in compiled plan"
        );
    }
    for expected_event in ["ready", "scored", "boost_changed", "selected"] {
        assert!(
            tables.handlers.iter().any(|h| tables.string(h.event) == Some(expected_event)),
            "expected outbound handler `{expected_event}` in compiled plan"
        );
    }

    // Decode .riv records and verify Scene3d, Scene3dEventSlot, ScriptInput*, and ShaderEffect records.
    let decoded = decode_riv_file(&file_scene.file, &BTreeMap::new()).expect("decode scene3d riv");
    let type_names: Vec<String> = decoded
        .objects
        .iter()
        .filter_map(|obj| type_symbol_for_key(obj.type_key))
        .collect();
    for expected in [
        "Scene3dBase",
        "Scene3dEventSlotBase",
        "ScriptInputNumberBase",
        "ScriptInputBooleanBase",
        "ScriptInputStringBase",
        "ScriptInputColorBase",
        "ScriptInputTriggerBase",
        "ScriptInputImageBase",
        "ScriptInputVideoBase",
        "ScriptInputModel3dBase",
        "ScriptInputMaterial3dBase",
        "ShaderEffectBase",
        "ScriptAssetBase",
        "Model3dAssetBase",
        "ShaderAssetBase",
    ] {
        assert!(
            type_names.iter().any(|n| n == expected),
            "expected `{expected}` in decoded .riv records, got: {type_names:?}"
        );
    }

    // Verify Scene3dBase fixed settings & all 5 Scene3dEventSlot payload kinds.
    let mut saw_tm = false;
    let mut saw_shadow = false;
    let mut saw_reduce = false;
    let mut event_slots: BTreeMap<String, u32> = BTreeMap::new();
    for obj in &decoded.objects {
        match type_symbol_for_key(obj.type_key).as_deref() {
            Some("Scene3dBase") => {
                for p in &obj.properties {
                    match (property_symbol_for_key(p.key).as_deref(), &p.value) {
                        (Some("Scene3dBase::toneMappingPropertyKey"), DecodedRuntimePropertyValue::Uint(1)) => saw_tm = true,
                        (Some("Scene3dBase::shadowModePropertyKey"), DecodedRuntimePropertyValue::Uint(2)) => saw_shadow = true,
                        (Some("Scene3dBase::reduceMotionPolicyPropertyKey"), DecodedRuntimePropertyValue::Uint(1)) => saw_reduce = true,
                        _ => {}
                    }
                }
            }
            Some("Scene3dEventSlotBase") => {
                let mut name = String::new();
                let mut kind = 0u32;
                for p in &obj.properties {
                    match (property_symbol_for_key(p.key).as_deref(), &p.value) {
                        (Some("ComponentBase::namePropertyKey"), DecodedRuntimePropertyValue::String(s)) => name = s.clone(),
                        (Some("Scene3dEventSlotBase::payloadKindPropertyKey"), DecodedRuntimePropertyValue::Uint(k)) => kind = *k,
                        _ => {}
                    }
                }
                event_slots.insert(name, kind);
            }
            _ => {}
        }
    }
    assert!(saw_tm, "Scene3dBase toneMapping=aces (1) must be emitted");
    assert!(saw_shadow, "Scene3dBase shadowMode=directional (2) must be emitted");
    assert!(saw_reduce, "Scene3dBase reduceMotionPolicy=pause (1) must be emitted");
    assert_eq!(event_slots.get("ready"), Some(&0));
    assert_eq!(event_slots.get("scored"), Some(&1));
    assert_eq!(event_slots.get("boost_changed"), Some(&2));
    assert_eq!(event_slots.get("selected"), Some(&3));
    assert_eq!(event_slots.get("idle"), Some(&0));
}

#[test]
fn refuses_scene3d_invalid_ranges_non_material3d_shader_unknown_emit_unknown_uniform_and_ui_children() {
    let shell = |line: &str| {
        format!(
            r#"use scene3d from "nux/graphics"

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
  view
    column width=320 height=320
{line}
"#
        )
    };

    let minimal_luau = "return function(scene: Scene3D<{}>)\n  return {}\nend\n";

    // 1. Out-of-range `time-scale=5` (> 4).
    let bad_ts = shell(r#"      scene3d "scripts/a.luau" width=200 height=200 time-scale=5"#);
    let files_ts = [("main.pr", bad_ts.as_str()), ("scripts/a.luau", minimal_luau)];
    let err = check_in(&files_ts, ASSETS, &[], "main").expect_err("time-scale=5 must fail");
    assert!(err.text(&files_ts).contains("scene3d.input_value"), "got:\n{}", err.text(&files_ts));

    // 2. Out-of-range `resolution-scale=0.1` (< 0.25).
    let bad_rs = shell(r#"      scene3d "scripts/a.luau" width=200 height=200 resolution-scale=0.1"#);
    let files_rs = [("main.pr", bad_rs.as_str()), ("scripts/a.luau", minimal_luau)];
    let err = check_in(&files_rs, ASSETS, &[], "main").expect_err("resolution-scale=0.1 must fail");
    assert!(err.text(&files_rs).contains("scene3d.input_value"), "got:\n{}", err.text(&files_rs));

    // 3. Invalid `shadow="soft"` and `reduce-motion="stop"`.
    let bad_sh = shell(r#"      scene3d "scripts/a.luau" width=200 height=200 shadow="soft""#);
    let files_sh = [("main.pr", bad_sh.as_str()), ("scripts/a.luau", minimal_luau)];
    let err = check_in(&files_sh, ASSETS, &[], "main").expect_err("shadow=soft must fail");
    assert!(err.text(&files_sh).contains("scene3d.input_value"), "got:\n{}", err.text(&files_sh));

    let bad_rm = shell(r#"      scene3d "scripts/a.luau" width=200 height=200 reduce-motion="stop""#);
    let files_rm = [("main.pr", bad_rm.as_str()), ("scripts/a.luau", minimal_luau)];
    let err = check_in(&files_rm, ASSETS, &[], "main").expect_err("reduce-motion=stop must fail");
    assert!(err.text(&files_rm).contains("scene3d.input_value"), "got:\n{}", err.text(&files_rm));

    // 4. `scene:material(...)` pointing to a 2D shader without `/// @hook material3d` / `fn fs_material`.
    let non_mat_luau = "return function(scene: Scene3D<{}>)\n  local m = scene:material(\"shaders/aurora.wgsl\")\n  return {}\nend\n";
    let ok_line = shell(r#"      scene3d "scripts/a.luau" width=200 height=200"#);
    let files_nm = [
        ("main.pr", ok_line.as_str()),
        ("scripts/a.luau", non_mat_luau),
        ("shaders/aurora.wgsl", AURORA_WGSL),
    ];
    let err = check_in(&files_nm, ASSETS, &[], "main").expect_err("non-Material3D shader must fail");
    assert!(err.text(&files_nm).contains("scene3d.script_kind"), "got:\n{}", err.text(&files_nm));

    // 5. `mat:set("bogus", ...)` refused with `material3d.unknown_uniform`.
    let bad_uni_luau = "return function(scene: Scene3D<{}>)\n  local m = scene:material(\"shaders/dissolve.wgsl\")\n  m:set(\"bogus\", 1.0)\n  return {}\nend\n";
    let files_uni = [
        ("main.pr", ok_line.as_str()),
        ("scripts/a.luau", bad_uni_luau),
        ("shaders/dissolve.wgsl", DISSOLVE_MATERIAL_WGSL),
    ];
    let err = check_in(&files_uni, ASSETS, &[], "main").expect_err("unknown material3d uniform must fail");
    assert!(err.text(&files_uni).contains("material3d.unknown_uniform"), "got:\n{}", err.text(&files_uni));

    // 6. `scene:emit("unknown")` refused with `scene3d.unknown_event`.
    let bad_emit_luau = "return function(scene: Scene3D<{}>)\n  scene:emit(\"unknown\")\n  return {}\nend\n";
    let files_em = [("main.pr", ok_line.as_str()), ("scripts/a.luau", bad_emit_luau)];
    let err = check_in(&files_em, ASSETS, &[], "main").expect_err("undeclared emit must fail");
    assert!(err.text(&files_em).contains("scene3d.unknown_event"), "got:\n{}", err.text(&files_em));

    // 7. UI child beneath `scene3d` refused with `scene3d.children`.
    let bad_child = shell("      scene3d \"scripts/a.luau\" width=200 height=200\n        text \"HUD\"");
    let files_ch = [("main.pr", bad_child.as_str()), ("scripts/a.luau", minimal_luau)];
    let err = check_in(&files_ch, ASSETS, &[], "main").expect_err("UI child inside scene3d must fail");
    assert!(err.text(&files_ch).contains("scene3d.children"), "got:\n{}", err.text(&files_ch));

    // 8. `scene:audio(...)` validates audio asset existence, kind, literal path, and emits `SceneAsset::Audio`.
    let audio_luau = "return function(scene: Scene3D<{}>)\n  local sfx = scene:audio(\"assets/hit.wav\")\n  sfx:play({ volume = 0.8, pitch = 1.1 })\n  return {}\nend\n";
    let files_aud = [("main.pr", ok_line.as_str()), ("scripts/a.luau", audio_luau)];
    let assets_with_audio = [
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 64, height: 64 }, bytes: 2048 },
        Asset { path: "assets/hit.wav", kind: AssetKind::Audio, bytes: 4096 },
    ];
    let (_, _, scene_aud) = compile_with_scene_in(&files_aud, &assets_with_audio, &[], "main", &HEADER)
        .expect("scene:audio with valid AssetKind::Audio must compile cleanly");
    assert!(
        scene_aud.assets.contains(&SceneAsset::Audio { path: "assets/hit.wav".to_owned() }),
        "expected SceneAsset::Audio in scene.assets, got {:?}",
        scene_aud.assets
    );

    let wrong_kind_aud = "return function(scene: Scene3D<{}>)\n  local sfx = scene:audio(\"assets/hero.png\")\n  return {}\nend\n";
    let files_aud_kind = [("main.pr", ok_line.as_str()), ("scripts/a.luau", wrong_kind_aud)];
    let err = check_in(&files_aud_kind, &assets_with_audio, &[], "main")
        .expect_err("scene:audio on picture must be refused");
    assert!(err.text(&files_aud_kind).contains("asset.kind"), "got:\n{}", err.text(&files_aud_kind));

    let computed_aud = "return function(scene: Scene3D<{}>)\n  local p = \"assets/hit.wav\"\n  local sfx = scene:audio(p)\n  return {}\nend\n";
    let files_aud_dyn = [("main.pr", ok_line.as_str()), ("scripts/a.luau", computed_aud)];
    let err = check_in(&files_aud_dyn, &assets_with_audio, &[], "main")
        .expect_err("computed scene:audio path must be refused");
    assert!(err.text(&files_aud_dyn).contains("scene3d.asset_path"), "got:\n{}", err.text(&files_aud_dyn));
}

#[test]
fn scene3d_checks_assets_in_emit_payloads_and_local_helpers_and_allows_video_named_events() {
    let ok_main = r#"use scene3d from "nux/graphics"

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
  state ready = false
  action on_ready(ok: boolean)
    ready = ok
  view
    column width=320 height=320
      scene3d "scripts/a.luau" width=200 height=200 ready=on_ready
"#;

    // 1. Missing model nested inside `scene:emit("ready", ...)` payload MUST be discovered and refused.
    let missing_in_emit = r#"
type Events = { ready: Event<boolean> }
return function(scene: Scene3D<{}, Events>)
    scene:emit("ready", scene:model("assets/missing.glb") ~= nil)
    return {}
end
"#;
    let files_emit_missing = [("main.pr", ok_main), ("scripts/a.luau", missing_in_emit)];
    let err = check_in(&files_emit_missing, ASSETS, &[], "main")
        .expect_err("missing model nested in scene:emit payload must be refused");
    assert!(
        err.text(&files_emit_missing).contains("assets/missing.glb"),
        "expected missing model path in diagnostic, got:\n{}",
        err.text(&files_emit_missing)
    );

    // 2. Valid assets in `scene:emit(...)` payloads and unannotated local helpers are bundled,
    //    while missing helper assets and bad uniforms on helper-returned materials are refused.
    let valid_helpers = r#"
type Events = { ready: Event<boolean> }

local function load_mat(s)
    return s:material("shaders/dissolve.wgsl")
end

local load_img = function(s)
    return s:image("assets/hero.png")
end

return function(scene: Scene3D<{}, Events>)
    local mat = load_mat(scene)
    mat:set("dissolve", 0.25)
    local _tex = load_img(scene)
    scene:emit("ready", scene:model("assets/trophy.glb") ~= nil)
    return {}
end
"#;
    let files_valid = [
        ("main.pr", ok_main),
        ("scripts/a.luau", valid_helpers),
        ("shaders/dissolve.wgsl", DISSOLVE_MATERIAL_WGSL),
    ];
    let (_, _, scene) = compile_with_scene_in(&files_valid, ASSETS, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("valid helper + emit payload assets must compile:\n{}", r.text(&files_valid)));
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/dissolve.wgsl".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Model3d { path: "assets/trophy.glb".to_owned() }));
    assert!(scene.assets.contains(&SceneAsset::Picture {
        path: "assets/hero.png".to_owned(),
        width: 256,
        height: 256,
    }));

    let bad_helper_uniform = r#"
type Events = { ready: Event<boolean> }
local function load_mat(s)
    return s:material("shaders/dissolve.wgsl")
end
return function(scene: Scene3D<{}, Events>)
    local mat = load_mat(scene)
    mat:set("bogus", 1.0)
    return {}
end
"#;
    let files_bad_uni = [
        ("main.pr", ok_main),
        ("scripts/a.luau", bad_helper_uniform),
        ("shaders/dissolve.wgsl", DISSOLVE_MATERIAL_WGSL),
    ];
    let err = check_in(&files_bad_uni, ASSETS, &[], "main")
        .expect_err("unknown uniform on helper-returned material must fail");
    assert!(
        err.text(&files_bad_uni).contains("material3d.unknown_uniform"),
        "got:\n{}",
        err.text(&files_bad_uni)
    );

    let missing_in_helper = r#"
type Events = { ready: Event<boolean> }
local load_missing = function(s)
    return s:model("assets/missing.glb")
end
return function(scene: Scene3D<{}, Events>)
    load_missing(scene)
    return {}
end
"#;
    let files_missing_helper = [("main.pr", ok_main), ("scripts/a.luau", missing_in_helper)];
    let err = check_in(&files_missing_helper, ASSETS, &[], "main")
        .expect_err("missing model inside local helper must be refused");
    assert!(
        err.text(&files_missing_helper).contains("assets/missing.glb"),
        "got:\n{}",
        err.text(&files_missing_helper)
    );

    // 3. Declared `<scene3d>` events sharing `<video>` event names compile cleanly.
    let video_names_pr = r#"use scene3d from "nux/graphics"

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
  state paused_hits = 0
  state playing_hits = 0
  state t = 0
  state d = 0
  action on_pause
    paused_hits = paused_hits + 1
  action on_playing
    playing_hits = playing_hits + 1
  action on_time(secs: number)
    t = secs
  action on_dur(secs: number)
    d = secs
  view
    column width=320 height=320
      scene3d "scripts/timeline.luau" width=200 height=200 pause=on_pause playing=on_playing timeupdate=on_time durationchange=on_dur
"#;
    let video_names_luau = r#"
type Events = {
    pause: Event,
    playing: Event,
    timeupdate: Event<number>,
    durationchange: Event<number>,
}
return function(scene: Scene3D<{}, Events>)
    scene:emit("pause")
    scene:emit("playing")
    scene:emit("timeupdate", 1.5)
    scene:emit("durationchange", 10.0)
    return {}
end
"#;
    let files_video_names = [
        ("main.pr", video_names_pr),
        ("scripts/timeline.luau", video_names_luau),
    ];
    let (plan, _, _) = compile_with_scene_in(&files_video_names, ASSETS, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("video-named scene3d events must compile:\n{}", r.text(&files_video_names)));
    let tables = plan.tables();
    for ev in ["pause", "playing", "timeupdate", "durationchange"] {
        assert!(
            tables.handlers.iter().any(|h| tables.string(h.event) == Some(ev)),
            "expected compiled handler for `{ev}`"
        );
    }
}
