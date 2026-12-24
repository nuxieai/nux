//! Differential parity tests proving `primer-compile`'s pure-Rust metered WGSL
//! reader (`primer_compile::wgsl::analyze`) and `scripted-resource-compiler`'s
//! `naga 29` IR reflector (`reflect_hook_wgsl` + `NXIF` RSTB section) agree on
//! `Inputs` fields, kinds, defaults, ranges, and Group 1 textures.

use primer_compile::wgsl::{WgslInputKind, analyze};
use primer_folder::compile_hook_shader_asset;
use scripted_resource_compiler::{
    ShaderGeometryKind, ShaderHookKind, UniformFieldKind, extract_shader_interface_from_rstb,
    reflect_hook_wgsl,
};

fn kind_matches(lhs: WgslInputKind, rhs: UniformFieldKind) -> bool {
    matches!(
        (lhs, rhs),
        (WgslInputKind::F32, UniformFieldKind::F32)
            | (WgslInputKind::Vec2, UniformFieldKind::Vec2)
            | (WgslInputKind::Vec3, UniformFieldKind::Vec3)
            | (WgslInputKind::Vec4, UniformFieldKind::Vec4)
            | (WgslInputKind::Color, UniformFieldKind::Color)
            | (WgslInputKind::Bool, UniformFieldKind::Bool)
            | (WgslInputKind::U32, UniformFieldKind::U32)
            | (WgslInputKind::I32, UniformFieldKind::I32)
    )
}

#[test]
fn primer_wgsl_reader_matches_naga_reflection_and_published_nxif_envelope() {
    let source = r#"
@group(1) @binding(1) var art: texture_2d<f32>;

struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// color default=#2288cc
    tint: vec4<f32>,
    /// default=0.5,0.25
    offset: vec2<f32>,
    /// default=true
    enabled: u32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let uv = in.uv + input.offset * sin(nux.time * input.speed);
    let sample = textureSample(art, art_sampler, uv);
    if (input.enabled != 0u) {
        return sample * input.tint;
    }
    return sample;
}
"#;

    let fast = analyze(source);
    assert!(fast.problems.is_empty(), "wgsl::analyze problems: {:?}", fast.problems);
    assert!(fast.has_fragment_entry);
    assert!(!fast.has_vertex_entry);

    let reflected = reflect_hook_wgsl(source, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("naga reflection must succeed");

    // 1. Differential parity: exact same field names, kinds, defaults, and ranges.
    assert_eq!(fast.inputs.len(), reflected.fields.len());
    for (a, b) in fast.inputs.iter().zip(reflected.fields.iter()) {
        assert_eq!(a.name, b.name);
        assert!(
            kind_matches(a.kind, b.kind),
            "kind mismatch for `{}`: {:?} vs {:?}",
            a.name,
            a.kind,
            b.kind
        );
        assert_eq!(a.default, b.default, "default mismatch for `{}`", a.name);
        assert_eq!(a.range, b.range, "range mismatch for `{}`", a.name);
    }

    // 2. Differential parity on Group 1 texture slots.
    assert_eq!(fast.textures.len(), reflected.textures.len());
    for (a, b) in fast.textures.iter().zip(reflected.textures.iter()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.binding, b.binding);
        assert_eq!(b.group, 1);
    }

    // 3. End-to-end published envelope contains all 4 backends + exact matching NXIF section.
    let envelope =
        compile_hook_shader_asset(source, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("publish hook shader must compile all 4 backends");
    assert_eq!(envelope.first().copied(), Some(0)); // unsigned envelope marker
    let rstb_bytes = &envelope[1..];
    let decoded = extract_shader_interface_from_rstb(rstb_bytes)
        .expect("published hook RSTB must carry NXIF section 129");
    assert_eq!(decoded, reflected);
    assert!(decoded.reads.uses_time);
    assert!(!decoded.reads.uses_pointer);
}

#[test]
fn paint_hook_parity_between_wgsl_reader_and_naga_reflector() {
    let source = r#"
struct Inputs {
    /// default=1.0 range=0..4
    shimmer: f32,
}

fn paint(c: NuxPaint) -> vec4<f32> {
    let wave = 0.5 + 0.5 * sin(c.uv.x * 6.283185 + c.time * input.shimmer);
    return vec4<f32>(wave, wave * 0.8, 1.0, 1.0);
}
"#;

    let fast = analyze(source);
    assert!(fast.problems.is_empty());
    assert!(fast.has_paint_fn);

    let reflected = reflect_hook_wgsl(source, ShaderHookKind::Paint, ShaderGeometryKind::Quad)
        .expect("paint reflection must succeed");
    assert_eq!(fast.inputs.len(), reflected.fields.len());
    assert_eq!(fast.inputs[0].name, reflected.fields[0].name);
    assert!(kind_matches(fast.inputs[0].kind, reflected.fields[0].kind));
    assert!(reflected.reads.uses_time);
    assert!(!reflected.reads.separate_glyphs);
}

#[test]
fn compact_single_line_inputs_struct_matches_naga_reflection() {
    let source = r#"
struct Inputs { speed: f32, count: u32, }

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv.x * input.speed, f32(input.count), 0.0, 1.0);
}
"#;
    let fast = analyze(source);
    assert!(fast.problems.is_empty(), "problems: {:?}", fast.problems);
    let reflected = reflect_hook_wgsl(source, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("naga reflection must succeed on compact struct");
    assert_eq!(fast.inputs.len(), reflected.fields.len());
    assert_eq!(fast.inputs.len(), 2);
    for (a, b) in fast.inputs.iter().zip(reflected.fields.iter()) {
        assert_eq!(a.name, b.name);
        assert!(kind_matches(a.kind, b.kind));
    }
}

#[test]
fn primer_folder_compile_refuses_invalid_wgsl_hooks_and_checks_glb_headers() {
    use primer_compile::{AssetKind, Header};
    use primer_folder::{Compiled, Folder, asset_kind, compile, reads_header};

    let header = Header { app: "app", experience: "wgsl-check", version: 1 };
    let main_surface = r#"use shader from "nux/graphics"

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
    column width=320 height=200
      shader "shaders/broken.wgsl" width=320 height=200
"#;
    let broken_surface_wgsl = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec3<f32>(in.uv, 0.0);
}
"#;
    let files = [("main.pr", main_surface), ("shaders/broken.wgsl", broken_surface_wgsl)];
    match compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(_) => panic!("invalid WGSL surface hook must fail primer_folder::compile"),
        Compiled::Refused(refused) => {
            assert_eq!(refused.refusals.len(), 1, "expected 1 refusal: {refused:?}");
            assert_eq!(refused.refusals[0].file, "shaders/broken.wgsl");
            assert_eq!(refused.refusals[0].id, "canvas.script_kind");
            assert!(
                refused.refusals[0].message.contains("shaders/broken.wgsl"),
                "unexpected message: {}",
                refused.refusals[0].message
            );
        }
    }

    // Invalid WGSL inside `shader-paint` must also fail `primer_folder::compile`.
    let main_paint = r#"use shader-paint from "nux/graphics"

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
    box width=200 height=80
      shader-paint "shaders/bad_paint.wgsl"
      text "Badge"
"#;
    let broken_paint_wgsl = r#"
fn paint(p: NuxPaint) -> vec4<f32> {
    return unknown_ident + p.uv.x;
}
"#;
    let paint_files = [("main.pr", main_paint), ("shaders/bad_paint.wgsl", broken_paint_wgsl)];
    match compile(&Folder { root: "main", header, files: &paint_files, assets: &[], drawings: &[] }) {
        Compiled::Built(_) => panic!("invalid WGSL paint hook must fail primer_folder::compile"),
        Compiled::Refused(refused) => {
            assert_eq!(refused.refusals.len(), 1);
            assert_eq!(refused.refusals[0].file, "shaders/bad_paint.wgsl");
        }
    }

    // `.glb` header validation via `reads_header` + `asset_kind`.
    assert!(reads_header("assets/trophy.glb"));
    assert_eq!(asset_kind("assets/trophy.glb", b"not a glb"), AssetKind::Other);
    let mut valid_glb = Vec::new();
    let json = b"{\"asset\":{\"version\":\"2.0\"}}";
    let total = 12 + 8 + json.len();
    valid_glb.extend_from_slice(b"glTF");
    valid_glb.extend_from_slice(&2u32.to_le_bytes());
    valid_glb.extend_from_slice(&(total as u32).to_le_bytes());
    valid_glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    valid_glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    valid_glb.extend_from_slice(json);
    assert_eq!(asset_kind("assets/trophy.glb", &valid_glb), AssetKind::Model3d);
}

#[test]
fn primer_folder_compile_refuses_non_premultiplied_alpha_with_canonical_id() {
    use primer_compile::Header;
    use primer_folder::{Compiled, Folder, compile};

    let header = Header { app: "app", experience: "wgsl-alpha", version: 1 };
    let main_pr = r#"use shader from "nux/graphics"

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
    column width=320 height=200
      shader "shaders/glow.wgsl" width=320 height=200
"#;
    let straight_wgsl = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let rgb = vec3<f32>(0.9, 0.3, 0.2);
    let a = smoothstep(0.1, 0.9, in.uv.x);
    return vec4<f32>(rgb, a);
}
"#;
    let files = [("main.pr", main_pr), ("shaders/glow.wgsl", straight_wgsl)];
    match compile(&Folder { root: "main", header, files: &files, assets: &[], drawings: &[] }) {
        Compiled::Built(_) => panic!("straight-alpha WGSL must be refused by primer_folder::compile"),
        Compiled::Refused(refused) => {
            assert_eq!(refused.refusals.len(), 1, "expected 1 refusal: {refused:?}");
            assert_eq!(refused.refusals[0].id, "shader.non_premultiplied_alpha");
            assert_eq!(refused.refusals[0].file, "shaders/glow.wgsl");
        }
    }
}
