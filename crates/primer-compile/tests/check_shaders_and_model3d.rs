//! End-to-end compilation, typechecking, refusal diagnostics, and scene record
//! emission for declarative GPU shaders (`shader`, `shader-effect`,
//! `shader-paint`) and native 3D models (`model3d`) in `nux/graphics`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use primer_compile::engine_keys::{property_symbol_for_key, type_symbol_for_key};
use primer_compile::{
    Asset, AssetKind, Header, ResolvedMedia, ResolvedPoster, check_in, check_in_with_media,
    compile_with_scene_in, emit_for_host, emit_with_warnings,
};
use primer_plan::{EngineValue, SceneAsset};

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

    let (plan, _, scene) = compile_with_scene_in(&files, ASSETS, &[], "main", &HEADER)
        .expect("declarative shaders + model3d must compile cleanly on command route");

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

    // Verify all emitted schema object records exist in the command-route plan tables.
    let type_names: Vec<&str> = plan
        .tables()
        .element_objects
        .iter()
        .filter_map(|obj| type_symbol_for_key(obj.kind))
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
    ] {
        assert!(
            type_names.iter().any(|&name| name == expected),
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
    let collect_paint_parents = |plan: &primer_plan::Plan| -> Vec<String> {
        let t = plan.tables();
        let mut parents: Vec<String> = Vec::new();
        for ei in 0..t.elements.len() {
            let objs = t.element_objects_of(primer_plan::ElementId(ei as u32)).expect("objects");
            for obj in objs {
                if type_symbol_for_key(obj.kind) == Some("ShaderPaintBase") {
                    let pid = obj.parent.expect("ShaderPaintBase must have parent") as usize;
                    parents.push(type_symbol_for_key(objs[pid].kind).unwrap_or_default().to_owned());
                }
            }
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
    let (mixed_stroke_plan, _, scene) = compile_with_scene_in(&mixed_stroke_files, ASSETS, &[], "main", &HEADER)
        .expect("svg stroke_uv shader-paint must compile cleanly on command route");

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "svg shader-paint must not emit Script assets"
    );
    assert!(scene.assets.contains(&SceneAsset::Shader { path: "shaders/stroke.wgsl".to_owned() }));
    assert_eq!(
        collect_paint_parents(&mixed_stroke_plan),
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
    let (fill_plan, _, _) =
        compile_with_scene_in(&mixed_fill_files, ASSETS, &[], "main", &HEADER)
            .expect("svg fill shader-paint must compile cleanly");
    assert_eq!(
        collect_paint_parents(&fill_plan),
        vec!["ShapeBase".to_owned(), "ShapeBase".to_owned()],
        "non-stroke_uv shader-paint must attach to every emitted SVG ShapeBase"
    );

    // 3. Fill-only SVG with reactive `p.stroke_uv` shader-paint compiles cleanly on
    //    command route without emitting orphaned bindings or synthesized strokes.
    let fill_only_src = program_shell(
        r##"      svg id="dot" viewBox="0 0 24 24" width=24 height=24
        circle cx=12 cy=12 r=8 fill="#ffffff"
      shader-paint "shaders/stroke.wgsl" target="dot" speed=speed opacity=tear
"##,
    );
    let fill_only_files = [("main.pr", fill_only_src.as_str()), ("shaders/stroke.wgsl", stroke_wgsl)];
    let (fill_only_plan, _, _) = compile_with_scene_in(&fill_only_files, ASSETS, &[], "main", &HEADER)
        .expect("fill-only svg with reactive stroke_uv shader-paint must compile cleanly on command route");
    assert!(
        collect_paint_parents(&fill_only_plan).is_empty(),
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
    let (decoy_plan, _, _) = compile_with_scene_in(&decoy_files, ASSETS, &[], "main", &HEADER)
        .expect("fill-only svg with comment/local stroke_uv decoy must compile on command route");
    assert_eq!(
        collect_paint_parents(&decoy_plan),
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

    // Inspect emitted TrimPathBase records on the command route.
    let t = plan.tables();
    let mut trim_records: Vec<(f32, f32, f32)> = Vec::new();
    let mut trim_type_key: Option<u16> = None;
    for (ei, el) in t.elements.iter().enumerate() {
        let objs = t.element_objects_of(primer_plan::ElementId(ei as u32)).expect("objects");
        for (pos, obj) in objs.iter().enumerate() {
            if type_symbol_for_key(obj.kind) == Some("TrimPathBase") {
                trim_type_key = Some(obj.kind);
                let pid = obj.parent.expect("TrimPathBase parent") as usize;
                assert_eq!(type_symbol_for_key(objs[pid].kind), Some("StrokeBase"), "TrimPathBase must sit under StrokeBase");
                let grand_id = objs[pid].parent.expect("StrokeBase parent") as usize;
                assert_eq!(type_symbol_for_key(objs[grand_id].kind), Some("ShapeBase"), "StrokeBase must sit under ShapeBase");
                let row = el.objects.start + pos as u32;
                let constants = t.constants_of(row).expect("constants");
                let get_f32 = |sym_name: &str| {
                    constants.iter().find_map(|c| {
                        (property_symbol_for_key(c.property) == Some(sym_name))
                            .then_some(match c.value {
                                EngineValue::Number(v) => Some(v),
                                _ => None,
                            })
                            .flatten()
                    })
                };
                let mode = constants.iter().find_map(|c| {
                    (property_symbol_for_key(c.property) == Some("TrimPathBase::modeValuePropertyKey"))
                        .then_some(match c.value {
                            EngineValue::Unsigned(v) => Some(v),
                            _ => None,
                        })
                        .flatten()
                });
                assert_eq!(mode, Some(1), "TrimPathBase mode must be Sequential (1)");
                trim_records.push((
                    get_f32("TrimPathBase::startPropertyKey").expect("start"),
                    get_f32("TrimPathBase::endPropertyKey").expect("end"),
                    get_f32("TrimPathBase::offsetPropertyKey").expect("offset"),
                ));
            }
        }
    }
    assert_eq!(trim_records.len(), 7, "all 7 stroked SVG parts must emit TrimPathBase");
    // Check that the path's exact (0.1, 0.75, -0.25) record is present.
    assert!(
        trim_records.iter().any(|&(s, e, o)| (s - 0.1).abs() < 1e-5 && (e - 0.75).abs() < 1e-5 && (o + 0.25).abs() < 1e-5),
        "expected path trim (0.1, 0.75, -0.25) in {trim_records:?}"
    );
    let trim_type = trim_type_key.expect("TrimPathBase type key");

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
    let (overshoot_plan, _, _) =
        compile_with_scene_in(&overshoot_files, ASSETS, &[], "main", &HEADER)
            .expect("static dash + overshoot trim animation must compile on command route");
    let ot = overshoot_plan.tables();
    let saw_dash_path = ot.element_objects.iter().any(|obj| type_symbol_for_key(obj.kind) == Some("DashPathBase"));
    let saw_trim_path = ot.element_objects.iter().any(|obj| type_symbol_for_key(obj.kind) == Some("TrimPathBase"));
    let mut max_keyframe_double = 0.0f64;
    for (pi, part) in ot.motion_parts.iter().enumerate() {
        if type_symbol_for_key(part.kind) == Some("KeyFrameDoubleBase") {
            for prop in ot.motion_constants_of(primer_plan::MotionPartId(pi as u32)).unwrap_or_default() {
                if property_symbol_for_key(prop.property) == Some("KeyFrameDoubleBase::valuePropertyKey")
                    && let EngineValue::Number(v) = prop.value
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

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "depth-tested custom shader must not emit Script assets"
    );

    // Command route: fixed `depth=true` emits as a constant on property 63019, and reactive
    // `depth=active` emits as a live binding on property 63019.
    let tables = plan.tables();
    assert!(
        tables.element_objects.iter().enumerate().any(|(row, obj)| {
            type_symbol_for_key(obj.kind) == Some("ShaderDrawableBase")
                && tables.constants_of(row as u32).unwrap_or_default().iter().any(|c| {
                    c.property == 63019
                        && property_symbol_for_key(c.property) == Some("ShaderDrawableBase::depthPropertyKey")
                        && matches!(c.value, EngineValue::Bool(true))
                })
        }),
        "fixed depth=true must emit ShaderDrawableBase::depthPropertyKey = Bool(true)"
    );
    assert!(
        tables.bindings.iter().any(|b| tables.string(b.key) == Some("depth")),
        "reactive depth=active must emit a `depth` binding"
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

    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "Tier 2 features must emit zero Luau scripts"
    );

    let tables = plan.tables();
    let mut saw_sunset = false;
    let mut saw_neon = false;
    let mut saw_shadow_true = false;
    for (row, obj) in tables.element_objects.iter().enumerate() {
        if type_symbol_for_key(obj.kind) != Some("Model3dBase") {
            continue;
        }
        for c in tables.constants_of(row as u32).unwrap_or_default() {
            match (c.property, property_symbol_for_key(c.property), &c.value) {
                (63067, Some("Model3dBase::environmentPresetPropertyKey"), EngineValue::Unsigned(4)) => {
                    saw_sunset = true;
                }
                (63067, Some("Model3dBase::environmentPresetPropertyKey"), EngineValue::Unsigned(5)) => {
                    saw_neon = true;
                }
                (63073, Some("Model3dBase::shadowPropertyKey"), EngineValue::Bool(true)) => {
                    saw_shadow_true = true;
                }
                _ => {}
            }
        }
    }
    assert!(saw_sunset, "Model3dBase environment=sunset (4) must be emitted");
    assert!(saw_neon, "Model3dBase environment=neon (5) must be emitted");
    assert!(saw_shadow_true, "Model3dBase shadow=true must be emitted");
    assert!(
        tables.bindings.iter().any(|b| tables.string(b.key) == Some("shadow")),
        "reactive shadow=active must emit a `shadow` binding"
    );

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

    // Verify Scene3d, Scene3dEventSlot, ScriptInput*, and ShaderEffect records in plan tables.
    let type_names: Vec<&str> = tables
        .element_objects
        .iter()
        .filter_map(|obj| type_symbol_for_key(obj.kind))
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
    ] {
        assert!(
            type_names.iter().any(|&n| n == expected),
            "expected `{expected}` in emitted plan records, got: {type_names:?}"
        );
    }

    // Verify Scene3dBase fixed settings & all Scene3dEventSlot payload kinds.
    let mut saw_tm = false;
    let mut saw_shadow = false;
    let mut saw_reduce = false;
    let mut event_slots: BTreeMap<String, u32> = BTreeMap::new();
    for (row, obj) in tables.element_objects.iter().enumerate() {
        match type_symbol_for_key(obj.kind) {
            Some("Scene3dBase") => {
                for c in tables.constants_of(row as u32).unwrap_or_default() {
                    match (property_symbol_for_key(c.property), &c.value) {
                        (Some("Scene3dBase::toneMappingPropertyKey"), EngineValue::Unsigned(1)) => saw_tm = true,
                        (Some("Scene3dBase::shadowModePropertyKey"), EngineValue::Unsigned(2)) => saw_shadow = true,
                        (Some("Scene3dBase::reduceMotionPolicyPropertyKey"), EngineValue::Unsigned(1)) => saw_reduce = true,
                        _ => {}
                    }
                }
            }
            Some("Scene3dEventSlotBase") => {
                let mut name = String::new();
                let mut kind = 0u32;
                for c in tables.constants_of(row as u32).unwrap_or_default() {
                    match (property_symbol_for_key(c.property), &c.value) {
                        (Some("ComponentBase::namePropertyKey"), EngineValue::Text(s)) => {
                            name = tables.string(*s).unwrap_or_default().to_owned();
                        }
                        (Some("Scene3dEventSlotBase::payloadKindPropertyKey"), EngineValue::Unsigned(k)) => kind = *k,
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

#[test]
fn refuses_non_premultiplied_alpha_and_allows_valid_premultiplied_shaders() {
    // 1. `@fragment` surface shader returning non-premultiplied alpha is refused with `shader.non_premultiplied_alpha`.
    let surface_main = program_shell(
        r#"      shader "shaders/straight.wgsl" width=240 height=120
"#,
    );
    let straight_surface = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.2, 0.6, 1.0);
    let a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
    return vec4<f32>(rgb, a);
}
"#;
    let files1 = [("main.pr", surface_main.as_str()), ("shaders/straight.wgsl", straight_surface)];
    let err1 = check_in(&files1, ASSETS, &[], "main")
        .expect_err("non-premultiplied @fragment return must be refused");
    assert_eq!(err1.refusals.len(), 1, "expected 1 refusal: {err1:?}");
    assert_eq!(err1.refusals[0].id, "shader.non_premultiplied_alpha");
    assert_eq!(err1.refusals[0].file, "shaders/straight.wgsl");
    assert!(
        err1.refusals[0].fix.contains("vec4<f32>(rgb * a, a)"),
        "expected fix hint, got: {}",
        err1.refusals[0].fix
    );

    // 2. `shader-paint` `fn paint(p: NuxPaint)` returning non-premultiplied alpha is refused.
    let paint_main = program_shell(
        r#"      box width=200 height=80
        shader-paint "shaders/straight_paint.wgsl"
        text "Badge"
"#,
    );
    let straight_paint = r#"
fn paint(p: NuxPaint) -> vec4<f32> {
    let a = smoothstep(0.0, 1.0, p.uv.x);
    return vec4<f32>(1.0, 0.8, 0.2, a);
}
"#;
    let files2 = [
        ("main.pr", paint_main.as_str()),
        ("shaders/straight_paint.wgsl", straight_paint),
    ];
    let err2 = check_in(&files2, ASSETS, &[], "main")
        .expect_err("non-premultiplied fn paint return must be refused");
    assert_eq!(err2.refusals.len(), 1, "expected 1 refusal: {err2:?}");
    assert_eq!(err2.refusals[0].id, "shader.non_premultiplied_alpha");
    assert_eq!(err2.refusals[0].file, "shaders/straight_paint.wgsl");

    // 3. Valid premultiplied forms compile cleanly:
    //    - `vec4<f32>(rgb * a, a)` and `vec4<f32>(vec3<f32>(a) * rgb, a)`
    //    - `let pm = rgb * raw_a; let a = clamp(raw_a, 0.0, 1.0); return vec4<f32>(pm, a);`
    //    - opaque `1.0` alpha and transparent `vec4<f32>(0.0)`
    //    - non-color helper `fn pack(...) -> vec4<f32>` ignored
    let valid_main = program_shell(
        r#"      shader "shaders/valid_surface.wgsl" width=240 height=120
      box width=200 height=80
        shader-paint "shaders/valid_paint.wgsl"
        text "Badge"
"#,
    );
    let valid_surface = r#"
fn pack(v: vec3<f32>, w: f32) -> vec4<f32> {
    return vec4<f32>(v, w);
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    if (in.uv.x < 0.05) {
        return vec4<f32>(0.0);
    }
    let packed = pack(vec3<f32>(in.uv, 0.5), 0.4);
    let raw_a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
    let a = clamp(raw_a, 0.0, 1.0);
    let pm = packed.rgb * raw_a;
    if (in.uv.y > 0.8) {
        return vec4<f32>(vec3<f32>(a) * packed.rgb, a);
    }
    if (in.uv.y < 0.1) {
        return vec4<f32>(packed.rgb, 1.0);
    }
    return vec4<f32>(pm, a);
}
"#;
    let valid_paint = r#"
fn paint(p: NuxPaint) -> vec4<f32> {
    let rgb = vec3<f32>(1.0, 0.8, 0.2);
    let a = smoothstep(0.0, 1.0, p.uv.x);
    return vec4<f32>(rgb * a, a);
}
"#;
    let files3 = [
        ("main.pr", valid_main.as_str()),
        ("shaders/valid_surface.wgsl", valid_surface),
        ("shaders/valid_paint.wgsl", valid_paint),
    ];
    compile_with_scene_in(&files3, ASSETS, &[], "main", &HEADER).unwrap_or_else(|r| {
        panic!("valid premultiplied shaders must compile cleanly:\n{}", r.text(&files3))
    });
}

#[test]
fn multipass_shader_skips_offscreen_pass_alpha_and_checks_final_pass() {
    let valid_multipass_wgsl = r#"
@group(1) @binding(1) var negative: texture_2d<f32>;
@group(1) @binding(2) var depth: texture_2d<f32>;

/// @pass ease scale=0.05 reads=ease.prev
@fragment
fn fs_ease(in: NuxVert) -> @location(0) vec4<f32> {
    let was = textureSampleLevel(ease_prev, ease_prev_sampler, vec2<f32>(0.5), 0.0);
    return vec4<f32>(mix(was.rgb, vec3<f32>(0.5), 0.1), 1.0);
}

/// @pass plate scale=0.5
@fragment
fn fs_plate(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSampleLevel(negative, negative_sampler, in.uv, 0.0).rgb;
    let z = textureSampleLevel(depth, depth_sampler, in.uv, 0.0).r;
    let calm = sign(z - 0.5) * smoothstep(0.1, 0.9, abs(z - 0.5));
    return vec4<f32>(c, calm * 0.5 + 0.5);
}

/// @pass bokeh scale=0.5 reads=plate,ease
@fragment
fn fs_bokeh(in: NuxVert) -> @location(0) vec4<f32> {
    let here = textureSampleLevel(plate, plate_sampler, in.uv, 0.0);
    let spread = abs(here.a * 2.0 - 1.0);
    return vec4<f32>(here.rgb, clamp(spread * 0.75, 0.0, 1.0));
}

/// @pass settle scale=0.5 reads=bokeh,ease
@fragment
fn fs_settle(in: NuxVert) -> @location(0) vec4<f32> {
    let mid = textureSampleLevel(bokeh, bokeh_sampler, in.uv, 0.0);
    return vec4<f32>(mid.rgb, mid.a);
}

/// @pass develop reads=settle,ease
@fragment
fn fs_develop(in: NuxVert) -> @location(0) vec4<f32> {
    let sharp = textureSampleLevel(negative, negative_sampler, in.uv, 0.0).rgb;
    let soft = textureSampleLevel(settle, settle_sampler, in.uv, 0.0);
    let film = mix(sharp, soft.rgb, smoothstep(0.03, 0.16, soft.a));
    return vec4<f32>(clamp(film, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;
    let main_ok = program_shell(
        r#"      shader "shaders/viewfinder.wgsl" width=320 height=320 negative="assets/hero.png" depth="assets/hero.png"
"#,
    );
    let files_ok = [("main.pr", main_ok.as_str()), ("shaders/viewfinder.wgsl", valid_multipass_wgsl)];
    compile_with_scene_in(&files_ok, ASSETS, &[], "main", &HEADER).unwrap_or_else(|r| {
        panic!("multipass shader with CoC-packing intermediate passes must compile cleanly:\n{}", r.text(&files_ok))
    });

    // Invalid final composited pass must STILL be refused with `shader.non_premultiplied_alpha`,
    // and only the final pass is flagged (never intermediate offscreen passes).
    let bad_final_wgsl = valid_multipass_wgsl.replace(
        "return vec4<f32>(clamp(film, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);",
        "let fade = smoothstep(0.1, 0.9, in.uv.y);\n    return vec4<f32>(clamp(film, vec3<f32>(0.0), vec3<f32>(1.0)), fade);",
    );
    let files_bad = [("main.pr", main_ok.as_str()), ("shaders/viewfinder.wgsl", bad_final_wgsl.as_str())];
    let err = check_in(&files_bad, ASSETS, &[], "main")
        .expect_err("non-premultiplied final @pass must be refused");
    assert_eq!(err.refusals.len(), 1, "expected exactly 1 refusal on final pass only: {err:?}");
    assert_eq!(err.refusals[0].id, "shader.non_premultiplied_alpha");
    assert!(
        err.refusals[0].message.contains("fs_develop"),
        "expected refusal on fs_develop, got: {}",
        err.refusals[0].message
    );
}

#[test]
fn shader_texture_bindings_resolve_nuxie_media_pictures_videos_and_choices() {
    let media_pr = r#"use picture, Picture, video, Video, model3d, Model3D from "nuxie/media"

shape FrameSource
  image_urls: string[]

shape Negative
  still: Picture
  depth: Picture

source harbor_negative(): Negative  needs server
  let still = picture(model="fal-ai/nano-banana-pro", prompt="harbor quay")
  let depth = picture(model="fal-ai/nano-banana-pro/edit", prompt="depth map", references=FrameSource(image_urls=[still.address]))
  Negative(still=still, depth=depth)

source mood_sky(mood: enum<"dawn", "dusk">): Picture  needs server
  let sky = picture(model="xai/grok-imagine-image-2.0", prompt=`${mood == "dawn" ? "dawn" : "dusk"} sky`)
  sky

source promo_clip(): Video  needs server
  let clip = video(model="xai/grok-imagine-video", prompt="waves on stone")
  clip

source compass_mesh(): Model3D  needs server
  let mesh = model3d(model="tripo3d/h3.1/text-to-3d", prompt="brass compass")
  mesh
"#;

    let main_pr = r#"use harbor_negative, mood_sky, promo_clip from "media"
use Paywall from "paywall"

routes nav
  paywall "/"

event client opened()

component App
  resource negative = harbor_negative()
  resource promo = promo_clip()
  state mood: enum<"dawn", "dusk"> = "dawn"
  resource sky = mood_sky(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("paywall"))

  action toggle_mood
    mood = mood == "dawn" ? "dusk" : "dawn"

  view
    for e in stack(nav) key=e.id
      Paywall(
        negative=negative.still.address,
        depth=negative.depth.address,
        sky=sky.address,
        clip=promo.address,
        poster=promo.poster,
        toggle=toggle_mood
      )
"#;

    let paywall_pr = r#"use shader, shader-effect, shader-paint from "nux/graphics"

component Viewfinder
  props
    negative: string
    depth: string

  view
    shader "shaders/viewfinder.wgsl" id="vf" width=320 height=320 negative=negative depth=depth

component Paywall
  props
    negative: string
    depth: string
    sky: string
    clip: string
    poster: string
    toggle: action

  view
    column id="page"
      Viewfinder(negative=negative, depth=depth)
      shader "shaders/sky.wgsl" id="sky_shader" width=320 height=180 art=sky
      shader "shaders/reel.wgsl" id="reel_shader" width=320 height=180 reel=clip
      box id="card" width=240 height=80
        shader-paint "shaders/paint_tex.wgsl" tex=poster
        text "Ready"
      shader-effect "shaders/fx_tex.wgsl" target="card" mask=depth
      button id="flip" press=toggle
        text "Flip"

preview "Preview with empty media placeholders"
  Paywall(negative="", depth="", sky="", clip="", poster="")
"#;

    let viewfinder_wgsl = r#"
@group(1) @binding(1) var negative: texture_2d<f32>;
@group(1) @binding(2) var depth: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(negative, negative_sampler, in.uv).rgb;
    let z = textureSample(depth, depth_sampler, in.uv).r;
    return vec4<f32>(c * (0.5 + 0.5 * z), 1.0);
}
"#;
    let sky_wgsl = r#"
@group(1) @binding(1) var art: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(art, art_sampler, in.uv).rgb, 1.0);
}
"#;
    let reel_wgsl = r#"
@group(1) @binding(1) var reel: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(reel, reel_sampler, in.uv).rgb, 1.0);
}
"#;
    let paint_tex_wgsl = r#"
@group(1) @binding(1) var tex: texture_2d<f32>;

fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(textureSample(tex, tex_sampler, p.uv).rgb, 1.0);
}
"#;
    let fx_tex_wgsl = r#"
@group(1) @binding(1) var mask: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let layer = textureSample(nux_layer, nux_sampler, in.uv);
    let m = textureSample(mask, mask_sampler, in.uv).r;
    return vec4<f32>(layer.rgb * m, layer.a * m);
}
"#;

    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("paywall.pr", paywall_pr),
        ("shaders/viewfinder.wgsl", viewfinder_wgsl),
        ("shaders/sky.wgsl", sky_wgsl),
        ("shaders/reel.wgsl", reel_wgsl),
        ("shaders/paint_tex.wgsl", paint_tex_wgsl),
        ("shaders/fx_tex.wgsl", fx_tex_wgsl),
    ];

    // 1. Unresolved stand-in check succeeds with zero folder assets and discovers all 5 media steps.
    let standin_checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("stand-in check failed:\n{}", r.text(&files)));
    assert_eq!(standin_checked.media_steps.len(), 5, "expected still, depth, dawn, dusk, clip");
    let recipe_of = |steps: &[primer_compile::MediaStep], key: &str| -> String {
        steps
            .iter()
            .find(|s| s.key == key)
            .unwrap_or_else(|| panic!("missing media step `{key}` in {:?}", steps.iter().map(|s| &s.key).collect::<Vec<_>>()))
            .recipe
            .clone()
    };
    let still_recipe = recipe_of(&standin_checked.media_steps, "negative/still");
    let dawn_recipe = recipe_of(&standin_checked.media_steps, "sky/dawn/sky");
    let dusk_recipe = recipe_of(&standin_checked.media_steps, "sky/dusk/sky");
    let clip_recipe = recipe_of(&standin_checked.media_steps, "promo/clip");

    let still_path = ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.jpg";
    let depth_path = ".nuxie/media/2222222222222222222222222222222222222222222222222222222222222222.png";
    let dawn_path = ".nuxie/media/3333333333333333333333333333333333333333333333333333333333333333.png";
    let dusk_path = ".nuxie/media/4444444444444444444444444444444444444444444444444444444444444444.png";
    let clip_path = ".nuxie/media/5555555555555555555555555555555555555555555555555555555555555555.mp4";
    let poster_path = ".nuxie/media/5555555555555555555555555555555555555555555555555555555555555555.mp4.poster.jpg";

    // First resolve step 1 (still) so we get step 2's (depth) resolved downstream recipe.
    let partial_media = [ResolvedMedia {
        recipe: &still_recipe,
        chosen: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
        path: still_path,
        width: 1024,
        height: 1024,
        bytes: 4096,
        duration_ms: 0,
        poster: None,
    }];
    let mid_checked = check_in_with_media(&files, &[], &[], &partial_media, "main")
        .unwrap_or_else(|r| panic!("partial resolved check failed:\n{}", r.text(&files)));
    let depth_recipe = mid_checked.media_steps[1].recipe.clone();

    let resolved_media = [
        partial_media[0],
        ResolvedMedia {
            recipe: &depth_recipe,
            chosen: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
            path: depth_path,
            width: 512,
            height: 512,
            bytes: 2048,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &dawn_recipe,
            chosen: "sha256:3333333333333333333333333333333333333333333333333333333333333333",
            path: dawn_path,
            width: 512,
            height: 512,
            bytes: 2048,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &dusk_recipe,
            chosen: "sha256:4444444444444444444444444444444444444444444444444444444444444444",
            path: dusk_path,
            width: 512,
            height: 512,
            bytes: 2048,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &clip_recipe,
            chosen: "sha256:5555555555555555555555555555555555555555555555555555555555555555",
            path: clip_path,
            width: 640,
            height: 360,
            bytes: 8192,
            duration_ms: 0,
            poster: Some(ResolvedPoster {
                path: poster_path,
                width: 640,
                height: 360,
                bytes: 1024,
            }),
        },
    ];

    // 2. Fully resolved check + emit registers every `.nuxie/media/*` asset in `scene.assets`
    //    and binds `ShaderInputImageBase` / `ShaderInputVideoBase` dynamically where needed.
    let resolved_checked = check_in_with_media(&files, &[], &[], &resolved_media, "main")
        .unwrap_or_else(|r| panic!("resolved check failed:\n{}", r.text(&files)));
    let host = emit_for_host(&resolved_checked, &files, &HEADER)
        .unwrap_or_else(|r| panic!("emit_for_host failed:\n{}", r.text(&files)));

    let pic_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    let vid_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Video { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();

    for expected in [still_path, depth_path, dawn_path, dusk_path, poster_path] {
        assert!(
            pic_paths.contains(&expected),
            "expected resolved media picture `{expected}` in scene.assets: {pic_paths:?}"
        );
    }
    assert!(
        vid_paths.contains(&clip_path),
        "expected resolved media video `{clip_path}` in scene.assets: {vid_paths:?}"
    );
    assert!(
        host.plan.tables().binding_targets.iter().any(|t| {
            t.kind == primer_plan::property::ValueKind::ImageAsset
                && property_symbol_for_key(t.property) == Some("ShaderInputImageBase::assetIdPropertyKey")
        }),
        "expected reactive ImageAsset binding targeting ShaderInputImageBase::assetIdPropertyKey"
    );

    // 3. Direct `Picture` record (missing `.address`), direct `Video` record, and `Model3D.address`
    //    are refused cleanly with actionable messages.
    let bad_picture_main = r#"use harbor_negative from "media"
use Picture from "nuxie/media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource negative = harbor_negative()
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(still=negative.still)

component Home
  props
    still: Picture
  view
    shader "shaders/sky.wgsl" width=200 height=200 art=still
"#;
    let bad_pic_files = [
        ("main.pr", bad_picture_main),
        ("media.pr", media_pr),
        ("shaders/sky.wgsl", sky_wgsl),
    ];
    let bad_pic_err = check_in_with_media(&bad_pic_files, &[], &[], &[], "main")
        .expect_err("bare Picture record in shader texture binding must be refused");
    assert_eq!(bad_pic_err.refusals[0].id, "canvas.input_value");
    assert!(
        bad_pic_err.refusals[0].message.contains("art=still.address"),
        "expected .address hint, got: {}",
        bad_pic_err.refusals[0].message
    );

    let bad_video_main = r#"use promo_clip from "media"
use Video from "nuxie/media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource promo = promo_clip()
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(clip=promo)

component Home
  props
    clip: Video
  view
    shader "shaders/reel.wgsl" width=200 height=200 reel=clip
"#;
    let bad_vid_files = [
        ("main.pr", bad_video_main),
        ("media.pr", media_pr),
        ("shaders/reel.wgsl", reel_wgsl),
    ];
    let bad_vid_err = check_in_with_media(&bad_vid_files, &[], &[], &[], "main")
        .expect_err("bare Video record in shader texture binding must be refused");
    assert_eq!(bad_vid_err.refusals[0].id, "canvas.input_value");
    assert!(
        bad_vid_err.refusals[0].message.contains("reel=clip.address"),
        "expected .address hint, got: {}",
        bad_vid_err.refusals[0].message
    );

    let bad_model_main = r#"use compass_mesh from "media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource compass = compass_mesh()
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home(mesh=compass.address)

component Home
  props
    mesh: string
  view
    shader "shaders/sky.wgsl" width=200 height=200 art=mesh
"#;
    let bad_model_files = [
        ("main.pr", bad_model_main),
        ("media.pr", media_pr),
        ("shaders/sky.wgsl", sky_wgsl),
    ];
    let bad_model_err = check_in_with_media(&bad_model_files, &[], &[], &[], "main")
        .expect_err("Model3D address in shader texture binding must be refused");
    assert_eq!(bad_model_err.refusals[0].id, "asset.kind");
}

#[test]
fn shader_multi_preview_empty_and_stub_retains_preview_assets_without_charging_prod_budget() {
    let media_pr = r#"use picture, Picture, video, Video from "nuxie/media"

source hero_pic(): Picture  needs server
  let still = picture(model="xai/grok-imagine-image-2.0", prompt="studio still")
  still

source hero_vid(): Video  needs server
  let clip = video(model="xai/grok-imagine-video", prompt="gentle tide")
  clip
"#;
    let card_pr = r#"use shader from "nux/graphics"

component Card
  props
    art: string
    reel: string

  view
    column
      shader "shaders/card.wgsl" width=240 height=160 art=art reel=reel

preview "Empty"
  Card(art="", reel="")

preview "Stub"
  Card(art="assets/stub.png", reel="assets/stub.mp4")

preview "Huge"
  Card(art="assets/huge_preview.png", reel="assets/huge_preview.mp4")
"#;
    let main_pr = r#"use hero_pic, hero_vid from "media"
use Card from "card"

routes nav
  home "/"

event client opened()

component App
  resource pic = hero_pic()
  resource vid = hero_vid()

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Card(art=pic.address, reel=vid.address)
"#;
    let card_wgsl = r#"
@group(1) @binding(1) var art: texture_2d<f32>;
@group(1) @binding(2) var reel: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(art, art_sampler, in.uv).rgb;
    let b = textureSample(reel, reel_sampler, in.uv).rgb;
    return vec4<f32>(mix(a, b, 0.5), 1.0);
}
"#;
    let assets = [
        Asset { path: "assets/stub.png", kind: AssetKind::Picture { width: 128, height: 128 }, bytes: 2048 },
        Asset { path: "assets/stub.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 4096 },
        // Oversized preview-only assets (> 20MB single-file / 50MB total budget) must NOT
        // trigger production `asset.too_large` while still remaining available for previews.
        Asset { path: "assets/huge_preview.png", kind: AssetKind::Picture { width: 256, height: 256 }, bytes: 60 * 1024 * 1024 },
        Asset { path: "assets/huge_preview.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 60 * 1024 * 1024 },
    ];
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("card.pr", card_pr),
        ("shaders/card.wgsl", card_wgsl),
    ];

    let checked = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("multi-preview shader check failed:\n{}", r.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|r| panic!("emit_for_host failed:\n{}", r.text(&files)));

    let pic_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Picture { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    let vid_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Video { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();

    assert!(
        pic_paths.contains(&"media/pic/still") && pic_paths.contains(&"assets/stub.png"),
        "expected both production media picture and preview stub in scene.assets: {pic_paths:?}"
    );
    assert!(
        vid_paths.contains(&"media/vid/clip.mp4") && vid_paths.contains(&"assets/stub.mp4"),
        "expected both production media video and preview stub in scene.assets: {vid_paths:?}"
    );
}

#[test]
fn shader_reactive_video_choices_emits_video_asset_binding_and_registers_all_choices() {
    let media_pr = r#"use video, Video from "nuxie/media"

source mood_reel(mood: enum<"calm", "hype">): Video  needs server
  let clip = video(model="xai/grok-imagine-video", prompt=`${mood == "calm" ? "calm sea" : "neon city"}`)
  clip
"#;
    let main_pr = r#"use mood_reel from "media"
use shader from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  state mood: enum<"calm", "hype"> = "calm"
  resource reel = mood_reel(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  action toggle
    mood = mood == "calm" ? "hype" : "calm"

  view
    for e in stack(nav) key=e.id
      Stage(clip=reel.address, toggle=toggle)

component Stage
  props
    clip: string
    toggle: action

  view
    column
      shader "shaders/reel.wgsl" width=320 height=180 reel=clip
      button id="flip" press=toggle
        text "Flip"
"#;
    let reel_wgsl = r#"
@group(1) @binding(1) var reel: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(reel, reel_sampler, in.uv).rgb, 1.0);
}
"#;
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("shaders/reel.wgsl", reel_wgsl),
    ];
    let checked = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("reactive video shader check failed:\n{}", r.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|r| panic!("emit_for_host failed:\n{}", r.text(&files)));

    let vid_paths: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Video { path, .. } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        vid_paths.contains(&"media/reel/calm/clip.mp4") && vid_paths.contains(&"media/reel/hype/clip.mp4"),
        "expected both reactive video choices in scene.assets: {vid_paths:?}"
    );
    assert!(
        host.plan.tables().binding_targets.iter().any(|t| {
            t.kind == primer_plan::property::ValueKind::VideoAsset
                && property_symbol_for_key(t.property) == Some("ShaderInputVideoBase::assetIdPropertyKey")
        }),
        "expected reactive VideoAsset binding targeting ShaderInputVideoBase::assetIdPropertyKey"
    );
}

#[test]
fn keyframes_animate_shader_model3d_and_scene3d_inputs_directly_and_by_heading() {
    const ORB_LUAU: &str = r##"
type Inputs = {
    tilt: Input<number>,
    accent: Input<Color>,
    enabled: Input<boolean>,
}
type Events = {}

return function(scene: Scene3D<Inputs, Events>)
    return {
        tilt = 0,
        accent = "#38bdf8",
        enabled = true,
    }
end
"##;

    // 1. Direct flat keyframes driven by `-primer-drag-timeline` and `scroll-timeline`,
    //    auto-emitting missing ShaderInput* / ScriptInput* slots + co-authored CSS box keys,
    //    PLUS joined headings from a parent container targeting `<model3d>`, `<shader>`, and `<scene3d>`.
    let main = r##"use shader, model3d, scene3d from "nux/graphics"

keyframes shader_scrub
  0% speed=0.2 tint=#2288cc offset="0.0, 0.0" time-scale=0.5 opacity=0.4
  100% speed=2.4 tint=#ff6600 offset="1.0, 0.5" time-scale=2.0 opacity=1

keyframes model_scrub
  0% yaw=-25 pitch=-10 distance=3.0 fov=30 animation-time=0 scale=0.9
  100% yaw=25 pitch=12 distance=2.2 fov=42 animation-time=1.5 scale=1.05

keyframes scene_scrub
  0% tilt=-15 accent=#112233 exposure=0.8 opacity=0.5
  100% tilt=30 accent=#ffaa00 exposure=1.6 opacity=1

keyframes choreo
  "hero_model"
    0% yaw=-15
    100% yaw=15
  "hero_shader"
    0% speed=0.5
    100% speed=2.0
  "hero_scene"
    0% tilt=0
    100% tilt=1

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
  state n = 0
  action done
    n = n + 1
  view
    column width=320 height=640
      box id="dragger" width=300 height=80 swiperight=done -primer-drag-timeline="--swipe x"
        text "Drag"
      scroll id="scroller" width=320 height=200 scroll-timeline="--page y"
        column width=320 height=500
          shader "shaders/aurora.wgsl" id="sh_direct" width=240 height=120 art="assets/hero.png" animation="shader_scrub linear" animation-timeline="--swipe"
          model3d "assets/trophy.glb" id="m_direct" width=200 height=200 animation="model_scrub linear" animation-timeline="--page"
          scene3d "scripts/orb.luau" id="s_direct" width=200 height=200 animation="scene_scrub linear" animation-timeline="--swipe"
          column id="group" width=300 height=200 animation="choreo linear" animation-timeline="--swipe"
            model3d "assets/trophy.glb" id="hero_model" width=100 height=100
            shader "shaders/aurora.wgsl" id="hero_shader" width=100 height=100 art="assets/hero.png"
            scene3d "scripts/orb.luau" id="hero_scene" width=100 height=100
"##;

    let files = [
        ("main.pr", main),
        ("shaders/aurora.wgsl", AURORA_WGSL),
        ("scripts/orb.luau", ORB_LUAU),
    ];

    let (plan, _, _) = compile_with_scene_in(&files, ASSETS, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("graphics keyframes must compile cleanly:\n{}", r.text(&files)));

    let t = plan.tables();
    let type_names: Vec<&str> = t
        .element_objects
        .iter()
        .filter_map(|o| type_symbol_for_key(o.kind))
        .collect();
    // Auto-emitted ShaderInputFloatBase, ShaderInputColorBase, ShaderInputVec2Base and
    // ScriptInputNumberBase, ScriptInputColorBase must exist even though none were written on the tags!
    for expected in [
        "ShaderDrawableBase",
        "ShaderInputFloatBase",
        "ShaderInputColorBase",
        "ShaderInputVec2Base",
        "Model3dBase",
        "Scene3dBase",
        "ScriptInputNumberBase",
        "ScriptInputColorBase",
    ] {
        assert!(
            type_names.contains(&expected),
            "expected auto-emitted or explicit `{expected}` in element_objects: {type_names:?}"
        );
    }

    // Verify KeyedProperty records target the expected shader/model3d/scene3d property keys!
    let mut keyed_prop_symbols: Vec<&str> = Vec::new();
    for (idx, part) in t.follow_parts.iter().enumerate() {
        if type_symbol_for_key(part.kind) == Some("KeyedPropertyBase")
            && let Some(consts) = t.follow_constants_of(primer_plan::FollowPartId(idx as u32))
        {
            for c in consts {
                if property_symbol_for_key(c.property) == Some("KeyedPropertyBase::propertyKeyPropertyKey")
                    && let EngineValue::Unsigned(target_key) = c.value
                    && let Some(sym) = property_symbol_for_key(target_key as u16)
                {
                    keyed_prop_symbols.push(sym);
                }
            }
        }
    }
    for expected_sym in [
        "ShaderInputFloatBase::valuePropertyKey",
        "ShaderInputColorBase::colorValuePropertyKey",
        "ShaderInputVec2Base::xPropertyKey",
        "ShaderInputVec2Base::yPropertyKey",
        "ShaderDrawableBase::timeScalePropertyKey",
        "Model3dBase::yawPropertyKey",
        "Model3dBase::pitchPropertyKey",
        "Model3dBase::distancePropertyKey",
        "Model3dBase::fovPropertyKey",
        "Model3dBase::animationTimePropertyKey",
        "Scene3dBase::exposurePropertyKey",
        "CustomPropertyNumberBase::propertyValuePropertyKey",
        "CustomPropertyColorBase::propertyValuePropertyKey",
        "TransformComponentBase::scaleXPropertyKey",
        "WorldTransformComponentBase::opacityPropertyKey",
    ] {
        assert!(
            keyed_prop_symbols.contains(&expected_sym),
            "expected KeyedProperty for `{expected_sym}`, got: {keyed_prop_symbols:?}"
        );
    }

    // 2. Refusals: bool uniform, texture uniform, out-of-range float, unknown model3d prop, bool scene3d input.
    let bad_cases = [
        (
            "bool shader uniform",
            "keyframes bad\n  0% active=0\n  100% active=1",
            r#"shader "shaders/aurora.wgsl" width=100 height=100 art="assets/hero.png" animation="bad 1s""#,
            "keyframes.property",
        ),
        (
            "texture shader input",
            "keyframes bad\n  0% art=0\n  100% art=1",
            r#"shader "shaders/aurora.wgsl" width=100 height=100 art="assets/hero.png" animation="bad 1s""#,
            "keyframes.property",
        ),
        (
            "out-of-range shader float uniform",
            "keyframes bad\n  0% speed=0\n  100% speed=5",
            r#"shader "shaders/aurora.wgsl" width=100 height=100 art="assets/hero.png" animation="bad 1s""#,
            "keyframes.value",
        ),
        (
            "unknown model3d property",
            "keyframes bad\n  0% bogus=0\n  100% bogus=1",
            r#"model3d "assets/trophy.glb" width=100 height=100 animation="bad 1s""#,
            "keyframes.property",
        ),
        (
            "non-numeric scene3d bool input",
            "keyframes bad\n  0% enabled=0\n  100% enabled=1",
            r#"scene3d "scripts/orb.luau" width=100 height=100 animation="bad 1s""#,
            "keyframes.property",
        ),
    ];

    for (label, kf, tag_line, expected_id) in bad_cases {
        let src = format!(
            r#"use shader, model3d, scene3d from "nux/graphics"

{kf}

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
    column width=320 height=480
      {tag_line}
"#
        );
        let bad_files = [
            ("main.pr", src.as_str()),
            ("shaders/aurora.wgsl", AURORA_WGSL),
            ("scripts/orb.luau", ORB_LUAU),
        ];
        let err = check_in(&bad_files, ASSETS, &[], "main")
            .expect_err(&format!("{label} must be refused"));
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "{label}: expected refusal `{expected_id}`, got: {:?}",
            err.refusals.iter().map(|r| (&r.id, &r.message)).collect::<Vec<_>>()
        );
    }
}

#[test]
fn keyframes_graphics_worked_colors_for_use_scope_reactive_conflicts_and_clip_time_aliases() {
    const GLOW_WGSL: &str = r#"
struct Inputs {
    /// default=0.5 range=0..2
    speed: f32,
    /// color default=#112233
    glow_color: vec4<f32>,
    /// color default=#112233
    scale: vec4<f32>,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>((input.glow_color.rgb + input.scale.rgb) * input.speed * 0.5, 1.0);
}
"#;

    const ORB_LUAU: &str = r##"
type Inputs = {
    tilt: Input<number>,
    accent: Input<Color>,
}
type Events = {}

return function(scene: Scene3D<Inputs, Events>)
    return {
        tilt = 0,
        accent = "#38bdf8",
    }
end
"##;

    // 1. Worked color expression (`fn accent_hex() -> string`) on `<shader>` (`glow_color`) and
    //    `<scene3d>` (`accent`) + keyframes with worked expressions played ONLY inside `for` and
    //    `<Use>` children + mixed `clip-time` / `animation-time` aliases merging into ONE track!
    let ok_src = r##"use shader, model3d, scene3d from "nux/graphics"

fn accent_hex(): string = "#ff6600"

fn end_opacity(): number = 0.9

keyframes glow_worked
  0% glow_color=#112233 scale=#112233 opacity=0.2
  100% glow_color=accent_hex() scale=accent_hex() opacity=end_opacity()

keyframes orb_worked
  0% accent=#38bdf8
  100% accent=accent_hex()

keyframes alias_merge
  0% clip-time=0
  100% animation-time=2

shape Item
  id: string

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

component Card
  slot
  view
    column width=200 height=200
      children

component Home
  state items: Item[] = [Item(id="a")]
  view
    column width=320 height=640
      for item in items key=item.id
        shader "shaders/glow.wgsl" width=120 height=120 animation="glow_worked 1s infinite"
      Card
        model3d "assets/trophy.glb" width=120 height=120 animation="alias_merge 1s infinite"
        scene3d "scripts/orb.luau" width=120 height=120 animation="orb_worked 1s infinite"
"##;
    let ok_files = [
        ("main.pr", ok_src),
        ("shaders/glow.wgsl", GLOW_WGSL),
        ("scripts/orb.luau", ORB_LUAU),
    ];
    let (plan, _, _) = compile_with_scene_in(&ok_files, ASSETS, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("worked color + for/Use + clip-time alias merge must compile:\n{}", r.text(&ok_files)));

    // Verify `alias_merge` emitted exactly ONE `Model3dBase::animationTimePropertyKey` track (not two!).
    let t = plan.tables();
    let mut anim_time_tracks = 0usize;
    for (idx, part) in t.motion_parts.iter().enumerate() {
        if type_symbol_for_key(part.kind) == Some("KeyedPropertyBase")
            && let Some(consts) = t.motion_constants_of(primer_plan::MotionPartId(idx as u32))
        {
            for c in consts {
                if property_symbol_for_key(c.property) == Some("KeyedPropertyBase::propertyKeyPropertyKey")
                    && let EngineValue::Unsigned(target_key) = c.value
                    && property_symbol_for_key(target_key as u16) == Some("Model3dBase::animationTimePropertyKey")
                {
                    anim_time_tracks += 1;
                }
            }
        }
    }
    assert_eq!(
        anim_time_tracks, 1,
        "0% clip-time + 100% animation-time must merge into exactly 1 animationTime track"
    );

    // 2. Worked color fn returning a non-color string on `<shader>` uniform must be refused (`keyframes.value`).
    let bad_worked_color = r##"use shader from "nux/graphics"

fn bogus_color(): string = "not-a-color"

keyframes bad_c
  0% glow_color=#112233
  100% glow_color=bogus_color()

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
    column width=320 height=480
      shader "shaders/glow.wgsl" width=120 height=120 animation="bad_c 1s infinite"
"##;
    let bad_worked_files = [("main.pr", bad_worked_color), ("shaders/glow.wgsl", GLOW_WGSL)];
    let err_wc = compile_with_scene_in(&bad_worked_files, ASSETS, &[], "main", &HEADER)
        .expect_err("worked color fn returning non-color string must be refused");
    assert!(
        err_wc.refusals.iter().any(|r| r.id == "keyframes.value" || r.id == "style.value"),
        "expected color validation refusal, got: {:?}",
        err_wc.refusals.iter().map(|r| (&r.id, &r.message)).collect::<Vec<_>>()
    );

    // 3. `clip-time` + `animation-time` on the SAME frame -> refused `keyframes.key_twice`;
    //    and across two joined blocks targeting the same `<model3d>` -> refused `keyframes.heading_overlap`.
    let same_frame_alias = r#"use model3d from "nux/graphics"

keyframes dup
  0% clip-time=0 animation-time=1
  100% clip-time=2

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
    column width=320 height=480
      model3d "assets/trophy.glb" width=120 height=120 animation="dup 1s infinite"
"#;
    let sf_files = [("main.pr", same_frame_alias)];
    let err_sf = check_in(&sf_files, ASSETS, &[], "main")
        .expect_err("clip-time + animation-time on same frame must be refused");
    assert!(
        err_sf.refusals.iter().any(|r| r.id == "keyframes.key_twice"),
        "expected keyframes.key_twice, got: {:?}",
        err_sf.refusals.iter().map(|r| (&r.id, &r.message)).collect::<Vec<_>>()
    );

    let overlap_alias = r#"use model3d from "nux/graphics"

keyframes own_k
  0% clip-time=0
  100% clip-time=1

keyframes outer_k
  "trophy"
    0% animation-time=0
    100% animation-time=2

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
    column width=320 height=480 animation="outer_k 1s infinite"
      model3d "assets/trophy.glb" id="trophy" width=120 height=120 animation="own_k 1s infinite"
"#;
    let ov_files = [("main.pr", overlap_alias)];
    let err_ov = check_in(&ov_files, ASSETS, &[], "main")
        .expect_err("clip-time + animation-time across two animations must be refused");
    assert!(
        err_ov.refusals.iter().any(|r| r.id == "keyframes.heading_overlap"),
        "expected keyframes.heading_overlap, got: {:?}",
        err_ov.refusals.iter().map(|r| (&r.id, &r.message)).collect::<Vec<_>>()
    );

    // 4. Reactive binding vs keyframe conflict refusals (`keyframes.missing_frame` & `animation.ends_bound`)
    //    on `<shader>`, `<model3d>`, and `<scene3d>`.
    for (label, kf, tag_line, expected_id) in [
        (
            "shader reactive speed missing 0% frame",
            "keyframes k\n  50% speed=1.5\n  100% speed=2.0",
            r#"shader "shaders/glow.wgsl" width=120 height=120 speed=val animation="k 1s infinite""#,
            "keyframes.missing_frame",
        ),
        (
            "shader reactive speed one-shot puts back",
            "keyframes k\n  0% speed=0.5\n  100% speed=1.5",
            r#"shader "shaders/glow.wgsl" width=120 height=120 speed=val animation="k 1s""#,
            "animation.ends_bound",
        ),
        (
            "model3d reactive yaw missing 100% frame",
            "keyframes k\n  0% yaw=-20\n  50% yaw=20",
            r#"model3d "assets/trophy.glb" width=120 height=120 yaw=val animation="k 1s infinite""#,
            "keyframes.missing_frame",
        ),
        (
            "model3d reactive yaw one-shot puts back",
            "keyframes k\n  0% yaw=-20\n  100% yaw=20",
            r#"model3d "assets/trophy.glb" width=120 height=120 yaw=val animation="k 1s""#,
            "animation.ends_bound",
        ),
        (
            "scene3d reactive tilt missing 0% frame",
            "keyframes k\n  50% tilt=10\n  100% tilt=20",
            r#"scene3d "scripts/orb.luau" width=120 height=120 tilt=val animation="k 1s infinite""#,
            "keyframes.missing_frame",
        ),
        (
            "scene3d reactive tilt one-shot puts back",
            "keyframes k\n  0% tilt=0\n  100% tilt=20",
            r#"scene3d "scripts/orb.luau" width=120 height=120 tilt=val animation="k 1s""#,
            "animation.ends_bound",
        ),
    ] {
        let src = format!(
            r#"use shader, model3d, scene3d from "nux/graphics"

{kf}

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
  state val = 1.0
  view
    column width=320 height=480
      {tag_line}
"#
        );
        let conflict_files = [
            ("main.pr", src.as_str()),
            ("shaders/glow.wgsl", GLOW_WGSL),
            ("scripts/orb.luau", ORB_LUAU),
        ];
        let err = compile_with_scene_in(&conflict_files, ASSETS, &[], "main", &HEADER)
            .expect_err(&format!("{label} must be refused"));
        assert!(
            err.refusals.iter().any(|r| r.id == expected_id),
            "{label}: expected `{expected_id}`, got: {:?}",
            err.refusals.iter().map(|r| (&r.id, &r.message)).collect::<Vec<_>>()
        );
    }
}

#[test]
fn scene3d_audio_input_binds_folder_and_nuxie_media_audio_and_rejects_bare_audio() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

source crack_sfx(): Audio  needs server
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt="crisp wax seal crack")
  clip

source mood_sfx(mood: enum<"calm", "hype">): Audio  needs server
  let prompt = mood == "calm" ? "soft glass chime" : "bright chime burst"
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt=prompt)
  clip
"#;
    let scene_luau = r#"
type Inputs = {
  static_sfx: Input<Audio>,
  crack: Input<Audio>,
  chime: Input<Audio>,
}

return function(scene: Scene3D<Inputs>)
  return {
    init = function(self)
      local a = scene:audio(self.static_sfx)
      local b = scene:audio(self.crack)
      local c = scene:audio(self.chime)
      a:play({ volume = 0.5 })
      b:play({ volume = 0.9 })
      c:play({ volume = 0.7 })
      return true
    end,
  }
end
"#;
    let main_pr = r#"use crack_sfx, mood_sfx from "media"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  state mood: enum<"calm", "hype"> = "calm"
  resource crack = crack_sfx()
  resource chime = mood_sfx(mood=mood)

  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Stage(crack=crack.address, chime=chime.address)

component Stage
  props
    crack: string
    chime: string

  view
    scene3d "scripts/stage.luau" width=320 height=240 static_sfx="assets/hit.wav" crack=crack chime=chime
"#;
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("scripts/stage.luau", scene_luau),
    ];
    let assets = [Asset {
        path: "assets/hit.wav",
        kind: AssetKind::Audio,
        bytes: 4096,
    }];
    let checked = check_in_with_media(&files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_eq!(checked.media_steps.len(), 3);
    assert_eq!(
        checked.used_media_steps.len(),
        3,
        "all 3 media audio steps bound to scene3d Input<Audio> must be marked used: {:?}",
        checked.used_media_steps
    );
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let audio_assets: Vec<&str> = host
        .scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Audio { path } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    for expected in [
        "assets/hit.wav",
        "media/crack/clip.mp3",
        "media/chime/calm/clip.mp3",
        "media/chime/hype/clip.mp3",
    ] {
        assert!(
            audio_assets.contains(&expected),
            "expected `{expected}` in scene.assets, got {audio_assets:?}"
        );
    }

    // Passing a bare `Audio` record (missing `.address`) to `Input<Audio>` is refused cleanly.
    let bad_main = r#"use crack_sfx from "media"
use Audio from "nuxie/media"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client opened()

component App
  resource crack = crack_sfx()
  on opened
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Stage(crack=crack)

component Stage
  props
    crack: Audio
  view
    scene3d "scripts/stage.luau" width=320 height=240 static_sfx="assets/hit.wav" crack=crack chime="assets/hit.wav"
"#;
    let bad_files = [
        ("main.pr", bad_main),
        ("media.pr", media_pr),
        ("scripts/stage.luau", scene_luau),
    ];
    let bad_err = check_in_with_media(&bad_files, &assets, &[], &[], "main")
        .expect_err("bare Audio record on scene3d Input<Audio> must be refused");
    assert_eq!(bad_err.refusals[0].id, "scene3d.input_value");
    assert!(
        bad_err.refusals[0].message.contains("crack=crack.address"),
        "expected .address hint, got: {}",
        bad_err.refusals[0].message
    );

    // Omitting an `Input<Audio>` attribute that the script passes to `scene:audio(self.<name>)`
    // is refused at compile time instead of failing at runtime.
    let unbound_main = r#"use scene3d from "nux/graphics"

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
      Stage()

component Stage
  view
    scene3d "scripts/stage.luau" width=320 height=240 static_sfx="assets/hit.wav" chime="assets/hit.wav"
"#;
    let unbound_files = [("main.pr", unbound_main), ("scripts/stage.luau", scene_luau)];
    let unbound_err = check_in_with_media(&unbound_files, &assets, &[], &[], "main")
        .expect_err("unbound scene:audio(self.<input>) must be refused");
    assert_eq!(unbound_err.refusals[0].id, "scene3d.input_value");
    assert!(
        unbound_err.refusals.iter().any(|r| r.message.contains("crack=...")),
        "expected missing crack binding message, got: {:?}",
        unbound_err.refusals
    );

    // Folder-only audio assets (with zero `media_steps` and zero images/videos/models)
    // still flow through child component props into `scene3d` `Input<Audio>`.
    let folder_only_luau = r#"
type Inputs = {
  hit: Input<Audio>,
}
return function(scene: Scene3D<Inputs>)
  return {
    init = function(self)
      scene:audio(self.hit):play()
      return true
    end,
  }
end
"#;
    let folder_only_main = r#"use scene3d from "nux/graphics"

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
      Stage(sfx="assets/hit.wav")

component Stage
  props
    sfx: string
  view
    scene3d "scripts/folder_only.luau" width=320 height=240 hit=sfx
"#;
    let folder_only_files = [
        ("main.pr", folder_only_main),
        ("scripts/folder_only.luau", folder_only_luau),
    ];
    let folder_checked = check_in_with_media(&folder_only_files, &assets, &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&folder_only_files)));
    let folder_host = emit_for_host(&folder_checked, &folder_only_files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&folder_only_files)));
    assert!(
        folder_host
            .scene
            .assets
            .iter()
            .any(|a| matches!(a, SceneAsset::Audio { path } if path == "assets/hit.wav")),
        "expected folder audio prop in scene.assets: {:?}",
        folder_host.scene.assets
    );
}

/// An explicit empty placeholder `model3d ""` compiles with no folder assets,
/// draws what an empty `video` draws, emits no model record or asset even
/// where its pose is set or keyed, warns `media.empty`, and maps its `"file"`
/// look entry. A bare `model3d` stays refused.
#[test]
fn empty_placeholder_model3d_compiles_as_a_box_with_no_model() {
    let main = |line: &str| {
        let shell = program_shell(&format!("      {line}\n"));
        // A `keyframes` block may key a pose only where a `model3d` plays it.
        let keyed: String = ["spin", "turn"]
            .into_iter()
            .filter(|name| line.contains(&format!("=\"{name} ")))
            .map(|name| {
                let (from, to) = if name == "turn" { (" opacity=0.5", " opacity=1") } else { ("", "") };
                format!("keyframes {name}\n  0% yaw=-20{from}\n  100% yaw=20{to}\n\n")
            })
            .collect();
        shell.replacen("theme\n", &format!("{keyed}theme\n"), 1)
    };
    let compile = |line: &str| {
        let main = main(line);
        let files = [("main.pr", main.as_str())];
        let program = check_in(&files, &[], &[], "main").unwrap_or_else(|r| panic!("`{line}` must check:\n{}", r.text(&files)));
        let (written, warnings) = emit_with_warnings(&program, &files, &HEADER);
        written.unwrap_or_else(|r| panic!("`{line}` must emit:\n{}", r.text(&files)));
        let empty: Vec<String> = warnings.warnings.iter().filter(|w| w.id == "media.empty").map(|w| w.message.clone()).collect();
        let host = emit_for_host(&program, &files, &HEADER).unwrap_or_else(|r| panic!("`{line}` must emit for the host:\n{}", r.text(&files)));
        (host, empty)
    };

    let (video, _) = compile(r#"video "" width=260 height=160"#);
    let (model, warned) = compile(r#"model3d "" width=260 height=160"#);
    assert_eq!(model.plan.tables().element_objects, video.plan.tables().element_objects, "an empty model draws what an empty video draws");
    assert!(
        model.plan.tables().element_objects.iter().any(|o| type_symbol_for_key(o.kind) == Some("SolidColorBase")),
        "an empty model draws the neutral fill"
    );
    assert_eq!(warned, ["Home has a 3D model with no file."]);

    for line in [
        r#"model3d "" width=260 height=160"#,
        r#"model3d "" width=260 height=160 yaw=30 pitch=tilt orbit=true environment="warm""#,
        r#"model3d "" width=260 height=160 animation="spin 1s infinite""#,
        r#"model3d "" width=260 height=160 animation="turn 1s""#,
        r#"if active
        model3d "" width=260 height=160 pitch=tilt animation="spin 1s infinite" -primer-exit-animation="turn 1s""#,
    ] {
        let (host, warned) = compile(line);
        assert!(host.scene.assets.is_empty(), "`{line}` must name no asset: {:?}", host.scene.assets);
        assert!(
            host.plan.tables().element_objects.iter().all(|o| type_symbol_for_key(o.kind) != Some("Model3dBase")),
            "`{line}` must write no model record"
        );
        assert_eq!(warned.len(), 1, "`{line}` must warn once: {warned:?}");
        let home = host.map.components.iter().find(|c| c.name == "Home").expect("Home in map");
        let mapped = home.elements.iter().find(|e| e.tag == "model3d").expect("model3d in map");
        assert!(mapped.looks.iter().any(|look| look.property == "file"), "`{line}` must map its file: {:?}", mapped.looks);
    }

    let bare = main("model3d width=260 height=160");
    let refused = check_in(&[("main.pr", bare.as_str())], &[], &[], "main").expect_err("a bare model3d must be refused");
    assert_eq!(refused.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["canvas.source"]);
}

/// `tag_library` names the library of every tag the shipped libraries
/// declare, as they are read, and of nothing else.
#[test]
fn every_tag_of_a_shipped_library_names_its_library() {
    let mut declared = 0;
    for &(path, text) in primer_compile::library::LIBRARIES {
        for declaration in primer_compile::read(text).file.declarations {
            if let primer_compile::syntax::Declaration::Tag(tag) = declaration {
                assert_eq!(primer_compile::library::tag_library(&tag.name.text), Some(path), "`{}`", tag.name.text);
                declared += 1;
            }
        }
    }
    assert!(declared > 0);
    for tag in ["column", "image", "video", "Card", ""] {
        assert_eq!(primer_compile::library::tag_library(tag), None, "`{tag}`");
    }
}
