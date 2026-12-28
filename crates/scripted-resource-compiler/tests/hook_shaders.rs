use scripted_resource_compiler::{
    ShaderGeometryKind, ShaderHookKind, ShaderPassSpec, UniformFieldKind,
    assemble_auto_wgsl_browser_shader_artifacts, assemble_auto_wgsl_publish_shader_artifact,
    assemble_hook_wgsl_browser_artifacts, assemble_hook_wgsl_publish_artifact,
    auto_wgsl_publish_refusal, decode_shader_interface, detect_declarative_hook_kind,
    encode_shader_interface, extract_shader_interface_from_rstb, reflect_hook_wgsl,
    validate_wgsl_shader_rstb, wgsl_publish_refusal,
};

fn rstb_variant_targets(rstb: &[u8]) -> Vec<u8> {
    let count = usize::from(rstb[6]);
    (0..count).map(|i| rstb[8 + i * 9]).collect()
}

#[test]
fn surface_aurora_compiles_all_four_backends_and_reflects_nxif() {
    let wgsl = r#"
struct Inputs {
    /// default=0.6 range=0..3
    speed: f32,
    /// default=0.0 range=0..1
    boost: f32,
    /// color default=#2288cc
    tint: vec4<f32>,
    /// default=1.0 range=0..1
    enabled: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let n = nux_fbm2d(in.uv * 4.0 + vec2<f32>(nux.time * input.speed, 0.0));
    let glow = clamp(0.35 + 0.45 * n + 0.5 * input.boost, 0.0, 1.0) * input.enabled;
    let linear = nux_srgb_to_linear(input.tint.rgb);
    return vec4<f32>(nux_linear_to_srgb(linear * glow), 1.0);
}
"#;

    let browser = assemble_hook_wgsl_browser_artifacts(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("browser hook shader should compile for WebGPU and WebGL2");

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("publish hook shader should compile for WebGPU, WebGL2, Metal, and Vulkan");

    assert_eq!(browser.interface, published.interface);
    assert_eq!(
        rstb_variant_targets(&published.rstb),
        vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13]
    );

    let iface = &published.interface;
    assert_eq!(iface.hook_kind, ShaderHookKind::Surface);
    assert_eq!(iface.geometry, ShaderGeometryKind::Quad);
    assert!(iface.reads.uses_time);
    assert!(!iface.reads.uses_pointer);
    assert!(!iface.reads.uses_layer);
    assert!(!iface.reads.uses_prev);
    assert!(!iface.reads.uses_stroke_uv);
    assert!(!iface.reads.separate_glyphs);

    // std140/WGSL alignment: speed@0 (4), boost@4 (4), tint@16 (16), active@32 (4) -> rounded 48
    assert_eq!(iface.ubo_size, 48);
    assert_eq!(iface.fields.len(), 4);
    assert_eq!(iface.fields[0].name, "speed");
    assert_eq!(iface.fields[0].kind, UniformFieldKind::F32);
    assert_eq!(iface.fields[0].byte_offset, 0);
    assert_eq!(iface.fields[0].range, Some((0.0, 3.0)));
    assert_eq!(iface.fields[0].default, Some([0.6, 0.0, 0.0, 0.0]));

    assert_eq!(iface.fields[2].name, "tint");
    assert_eq!(iface.fields[2].kind, UniformFieldKind::Color);
    assert_eq!(iface.fields[2].byte_offset, 16);
    assert_eq!(iface.fields[2].byte_size, 16);

    assert_eq!(iface.fields[3].name, "enabled");
    assert_eq!(iface.fields[3].byte_offset, 32);

    // Verify NXIF section inside all three emitted RSTBs round-trips identically.
    for rstb in [&browser.web_gpu_rstb, &browser.web_gl2_rstb, &published.rstb] {
        let decoded = extract_shader_interface_from_rstb(rstb)
            .expect("RSTB must include a valid NXIF section 129");
        assert_eq!(&decoded, iface);
    }
}

#[test]
fn static_shader_without_time_marks_uses_time_false_for_zero_idle_cost() {
    let wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    split: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let v = select(0.2, 0.9, in.uv.x > input.split);
    return vec4<f32>(v, v, v, 1.0);
}
"#;

    let iface = reflect_hook_wgsl(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("static shader should reflect");
    assert!(!iface.reads.uses_time);
    assert!(!iface.reads.uses_pointer);
    assert_eq!(iface.ubo_size, 16);
}

#[test]
fn interprocedural_helper_tracks_time_and_pointer_reads() {
    let wgsl = r#"
fn sample_ripple(uv: vec2<f32>) -> f32 {
    let d = length(uv - vec2<f32>(nux.pointer_x, nux.pointer_y));
    return sin(d * 20.0 - nux.time * 4.0) * nux.pointer_down;
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let r = 0.5 + 0.5 * sample_ripple(in.uv);
    return vec4<f32>(r, r, r, 1.0);
}
"#;

    let iface = reflect_hook_wgsl(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("helper shader should reflect");
    assert!(iface.reads.uses_time);
    assert!(iface.reads.uses_pointer);
    assert_eq!(iface.ubo_size, 0);
    assert!(iface.fields.is_empty());
}

#[test]
fn layer_effect_with_grid_geometry_and_texture_compiles_all_backends() {
    let wgsl = r#"
struct Inputs {
    /// default=0.0 range=0..1
    progress: f32,
    /// color default=#c9ccd6
    back: vec4<f32>,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let curled_uv = clamp(in.uv + vec2<f32>(0.0, sin(in.uv.x * NUX_PI) * input.progress * 0.1), vec2<f32>(0.0), vec2<f32>(1.0));
    let layer = textureSample(nux_layer, nux_sampler, curled_uv);
    return mix(layer, input.back, input.progress * 0.25);
}
"#;

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Grid,
    )
    .expect("layer effect with grid geometry should compile to all 4 backends");

    assert_eq!(published.interface.hook_kind, ShaderHookKind::LayerEffect);
    assert_eq!(published.interface.geometry, ShaderGeometryKind::Grid);
    assert!(published.interface.reads.uses_layer);
    assert!(!published.interface.reads.uses_time);
    assert!(!published.interface.reads.uses_prev);
}

#[test]
fn surface_with_feedback_prev_and_user_texture_compiles_all_backends() {
    let wgsl = r#"
@group(1) @binding(1) var art: texture_2d<f32>;

struct Inputs {
    /// default=0.92 range=0..1
    decay: f32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let prev = textureSample(nux_prev, nux_sampler, in.uv);
    let pic = textureSample(art, art_sampler, in.uv);
    return mix(pic, prev, input.decay);
}
"#;

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("feedback + user texture shader should compile to all 4 backends");

    assert!(published.interface.reads.uses_prev);
    assert!(!published.interface.reads.uses_layer);
    assert_eq!(published.interface.textures.len(), 1);
    assert_eq!(published.interface.textures[0].name, "art");
    assert_eq!(published.interface.textures[0].group, 1);
    assert_eq!(published.interface.textures[0].binding, 1);
    assert!(published.interface.textures[0].sampled);
}

#[test]
fn custom_instanced_vertex_shader_compiles_all_backends() {
    let wgsl = r#"
struct Inputs {
    /// default=0.0
    burst_at: f32,
}

struct ParticleOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) hue: f32,
}

@vertex
fn vs_main(
    @builtin(vertex_index) v: u32,
    @builtin(instance_index) inst: u32,
) -> ParticleOut {
    let age = max(0.0, nux.time - input.burst_at);
    let rnd = nux_random3(vec3<i32>(i32(inst), 7, 13));
    let angle = rnd.x * NUX_TAU;
    let speed = 0.3 + rnd.y * 0.7;
    let cx = cos(angle) * speed * age;
    let cy = sin(angle) * speed * age - 0.5 * age * age;
    let quad = array<vec2<f32>, 3>(
        vec2<f32>(-0.02, -0.02),
        vec2<f32>(0.02, -0.02),
        vec2<f32>(0.0, 0.03),
    );
    var out: ParticleOut;
    out.pos = vec4<f32>(cx + quad[v % 3u].x, cy + quad[v % 3u].y, 0.0, 1.0);
    out.hue = rnd.z;
    return out;
}

@fragment
fn fs_main(in: ParticleOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.hue, 0.7, 1.0 - in.hue, 1.0);
}
"#;

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Custom,
    )
    .expect("instanced vertex shader should compile to all 4 backends");

    assert!(published.interface.reads.uses_time);
    assert_eq!(published.interface.geometry, ShaderGeometryKind::Custom);
    assert_eq!(published.interface.fields.len(), 1);
    assert_eq!(published.interface.fields[0].name, "burst_at");
}

#[test]
fn paint_hook_preserves_ligatures_until_per_glyph_fields_are_read() {
    // 1. Box-UV + line_index only -> separate_glyphs MUST be false, uses_time false, uses_stroke_uv false.
    let whole_run_wgsl = r#"
fn paint(c: NuxPaint) -> vec4<f32> {
    let band = f32(c.line_index) * 0.25 + c.uv.x;
    return vec4<f32>(band, 0.5, 1.0, 1.0);
}
"#;
    let whole = assemble_hook_wgsl_publish_artifact(
        whole_run_wgsl,
        ShaderHookKind::Paint,
        ShaderGeometryKind::Quad,
    )
    .expect("whole-run paint shader should compile to all 4 backends");
    assert!(!whole.interface.reads.separate_glyphs);
    assert!(!whole.interface.reads.uses_stroke_uv);
    assert!(!whole.interface.reads.uses_time);

    // 2. Reading stroke_uv + time -> uses_stroke_uv = true, uses_time = true, separate_glyphs = false.
    let stroke_wgsl = r#"
fn paint(c: NuxPaint) -> vec4<f32> {
    let pulse = 0.5 + 0.5 * sin(c.stroke_uv.x * NUX_TAU - c.time * 3.0);
    let core = 1.0 - abs(c.stroke_uv.y * 2.0 - 1.0);
    return vec4<f32>(pulse * core, core, 1.0, 1.0);
}
"#;
    let stroke = reflect_hook_wgsl(stroke_wgsl, ShaderHookKind::Paint, ShaderGeometryKind::Quad)
        .expect("stroke paint shader should reflect");
    assert!(stroke.reads.uses_stroke_uv);
    assert!(stroke.reads.uses_time);
    assert!(!stroke.reads.separate_glyphs);

    // 3. Reading glyph_uv through a helper -> separate_glyphs = true!
    let glyph_wgsl = r#"
fn wave_inside_glyph(c: NuxPaint) -> f32 {
    return step(0.5, c.glyph_uv.y);
}

fn paint(c: NuxPaint) -> vec4<f32> {
    let w = wave_inside_glyph(c);
    return vec4<f32>(0.1, 0.5 + 0.5 * w, 0.9, 1.0);
}
"#;
    let glyph = reflect_hook_wgsl(glyph_wgsl, ShaderHookKind::Paint, ShaderGeometryKind::Quad)
        .expect("per-glyph paint shader should reflect");
    assert!(glyph.reads.separate_glyphs);
    assert!(!glyph.reads.uses_stroke_uv);
    assert!(!glyph.reads.uses_time);
}

#[test]
fn nxif_decoder_rejects_malformed_and_trailing_bytes() {
    let wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    amount: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.amount, 0.0, 0.0, 1.0);
}
"#;
    let iface = reflect_hook_wgsl(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad).unwrap();
    let encoded = encode_shader_interface(&iface).unwrap();
    assert_eq!(decode_shader_interface(&encoded), Some(iface));

    // Trailing byte must be rejected.
    let mut with_trailing = encoded.clone();
    with_trailing.push(0);
    assert_eq!(decode_shader_interface(&with_trailing), None);

    // Truncated bytes must be rejected.
    assert_eq!(decode_shader_interface(&encoded[..encoded.len() - 1]), None);

    // Wrong magic must be rejected.
    let mut bad_magic = encoded;
    bad_magic[0] = b'X';
    assert_eq!(decode_shader_interface(&bad_magic), None);
}

#[test]
fn hook_compiler_refuses_invalid_contracts_clearly() {
    // 1. Default outside declared range.
    let bad_default = r#"
struct Inputs {
    /// default=5.0 range=0..1
    amount: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.amount, 0.0, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(bad_default, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .unwrap_err();
    assert!(format!("{err:?}").contains("outside range"));

    // 2. Inverted range.
    let bad_range = r#"
struct Inputs {
    /// range=2..1
    amount: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.amount, 0.0, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(bad_range, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .unwrap_err();
    assert!(format!("{err:?}").contains("min <= max"));

    // 3. `color` annotation on scalar f32.
    let bad_color = r#"
struct Inputs {
    /// color
    amount: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.amount, 0.0, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(bad_color, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .unwrap_err();
    assert!(format!("{err:?}").contains("expected vec4<f32>"));

    // 4. `nux_layer` used in a Surface hook.
    let wrong_hook = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}
"#;
    let err = reflect_hook_wgsl(wrong_hook, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .unwrap_err();
    assert!(format!("{err:?}").contains("only available in shader-effect"));

    // 5. Reserved `nux_` field name in Inputs.
    let reserved_field = r#"
struct Inputs {
    nux_secret: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.nux_secret, 0.0, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(
        reserved_field,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .unwrap_err();
    assert!(format!("{err:?}").contains("reserved prefix"));
}

#[test]
fn raw_canvas_shaders_with_comments_or_paint_helpers_stay_on_raw_path() {
    // Comment mentioning `fn paint(` and `nux_assemble_shader_asset`, plus a helper `fn paint`.
    let raw_canvas = r#"
// Built with nux_assemble_shader_asset; note fn paint(c: NuxPaint) is not used here.
fn paint(v: f32) -> vec4<f32> {
    return vec4<f32>(v, 0.2, 0.8, 1.0);
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(idx & 1u) * 4 - 1);
    let y = f32(i32((idx >> 1u) & 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return paint(0.5);
}
"#;
    assert_eq!(detect_declarative_hook_kind(raw_canvas), None);
    let artifacts = assemble_auto_wgsl_browser_shader_artifacts(raw_canvas)
        .expect("raw canvas shader must stay on raw path");
    assert_eq!(
        extract_shader_interface_from_rstb(&artifacts.web_gpu_rstb),
        None
    );

    let fixture = include_str!("../fixtures/fullscreen_triangle.wgsl");
    assert_eq!(detect_declarative_hook_kind(fixture), None);
}

#[test]
fn canonical_validation_accepts_compiled_hook_artifacts_and_rejects_tampering() {
    let wgsl = r#"
struct Inputs {
    /// default=0.5 range=0..1
    amount: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv.x * input.amount, nux.time, 0.0, 1.0);
}
"#;
    let browser =
        assemble_hook_wgsl_browser_artifacts(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("browser hook compiles");
    let published =
        assemble_hook_wgsl_publish_artifact(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("publish hook compiles");

    validate_wgsl_shader_rstb(&browser.web_gpu_rstb)
        .expect("canonical validator must accept compiled hook WebGPU RSTB");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("canonical validator must accept compiled hook publish RSTB");

    // Flipping a bit inside the NXIF section (uses_time flag) must be rejected.
    let mut tampered = published.rstb.clone();
    let nxif_pos = tampered
        .windows(4)
        .position(|w| w == b"NXIF")
        .expect("NXIF magic present");
    tampered[nxif_pos + 7] ^= 1;
    assert!(
        validate_wgsl_shader_rstb(&tampered).is_err(),
        "tampered NXIF section must fail canonical validation"
    );
}

#[test]
fn non_ascii_hex_default_returns_error_without_panicking() {
    // 3 bytes in UTF-8 ("é" is 2 bytes + "a" is 1 byte = 3 bytes, matching 3-char hex length).
    let bad_utf8_hex = "struct Inputs {\n    /// default=#éa\n    tint: vec4<f32>,\n}\n@fragment\nfn fs_main(in: NuxVert) -> @location(0) vec4<f32> { return input.tint; }\n";
    let err = reflect_hook_wgsl(bad_utf8_hex, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect_err("non-ASCII hex default must fail cleanly");
    assert!(err.to_string().contains("invalid hex color"));
}

#[test]
fn reads_through_helper_returned_frame_and_paint_structs_are_detected() {
    let frame_ret = r#"
fn get_frame() -> NuxFrame {
    return nux;
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let t = get_frame().time;
    return vec4<f32>(sin(t), 0.0, 0.0, 1.0);
}
"#;
    let iface = reflect_hook_wgsl(frame_ret, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("frame-returning helper should reflect");
    assert!(iface.reads.uses_time, "must detect nux.time through CallResult");
    assert!(!iface.reads.uses_pointer);

    let paint_ret = r#"
fn id_paint(c: NuxPaint) -> NuxPaint {
    return c;
}
fn paint(c: NuxPaint) -> vec4<f32> {
    let g = id_paint(c).glyph_uv.x;
    return vec4<f32>(g, 0.0, 0.0, 1.0);
}
"#;
    let p_iface = reflect_hook_wgsl(paint_ret, ShaderHookKind::Paint, ShaderGeometryKind::Quad)
        .expect("paint-returning helper should reflect");
    assert!(
        p_iface.reads.separate_glyphs,
        "must detect c.glyph_uv through CallResult"
    );
}

#[test]
fn input_annotations_attach_to_attributed_fields_without_leaking() {
    let wgsl = r#"
struct Inputs {
    /// default=0.8 range=0..1
    @align(16) amount: f32,
    other: f32,
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.amount, input.other, 0.0, 1.0);
}
"#;
    let iface = reflect_hook_wgsl(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect("attributed Inputs field should reflect");
    assert_eq!(iface.fields.len(), 2);
    assert_eq!(iface.fields[0].name, "amount");
    assert_eq!(iface.fields[0].default, Some([0.8, 0.0, 0.0, 0.0]));
    assert_eq!(iface.fields[0].range, Some((0.0, 1.0)));
    assert_eq!(iface.fields[1].name, "other");
    assert_eq!(iface.fields[1].default, None);
    assert_eq!(iface.fields[1].range, None);
}

#[test]
fn multiline_texture_binding_pairs_sampler_and_rejects_invalid_texture_slots_or_types() {
    let multiline = r#"
@group(1)
@binding(1)
var art: texture_2d<f32>;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(art, art_sampler, in.uv);
}
"#;
    let published =
        assemble_hook_wgsl_publish_artifact(multiline, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("multiline texture declaration must pair art_sampler");
    assert_eq!(published.interface.textures.len(), 1);
    assert_eq!(published.interface.textures[0].name, "art");

    // Out-of-range binding slot (binding 8) must be rejected.
    let bad_slot = r#"
@group(1) @binding(8) var extra: texture_2d<f32>;
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureLoad(extra, vec2<i32>(0, 0), 0);
}
"#;
    let err = reflect_hook_wgsl(bad_slot, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect_err("Group 1 texture outside 1..=7 must be rejected");
    assert!(err.to_string().contains("1..=7"));

    // Integer texture must be rejected.
    let int_tex = r#"
@group(1) @binding(1) var mask: texture_2d<u32>;
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let v = textureLoad(mask, vec2<i32>(0, 0), 0);
    return vec4<f32>(f32(v.x), 0.0, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(int_tex, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect_err("integer texture_2d<u32> must be rejected");
    assert!(err.to_string().contains("texture_2d<f32>"));
}

#[test]
fn mismatched_fragment_location_input_is_rejected_and_directives_stay_at_top() {
    let bad_loc = r#"
@fragment
fn fs_main(@location(1) extra: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(extra, 0.0, 1.0);
}
"#;
    let err = reflect_hook_wgsl(bad_loc, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect_err("fragment reading missing @location(1) must be rejected");
    assert!(err.to_string().contains("@location(1)"));

    // Leading global WGSL diagnostic directive must stay above the generated prelude.
    let with_directive = r#"
diagnostic(off, derivative_uniformity);

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
"#;
    let published = assemble_hook_wgsl_publish_artifact(
        with_directive,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("leading WGSL diagnostic directive must compile cleanly");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("directive-prefixed hook artifact must pass canonical validation");
}

#[test]
fn authored_line_numbers_and_raw_publish_refusal_text_are_preserved() {
    let bad_hook = "struct Inputs {\n    speed: f32,\n}\n@fragment\nfn fs_main(in: NuxVert) -> @location(0) vec4<f32> {\n    return unknown_symbol;\n}\n";
    let err = reflect_hook_wgsl(bad_hook, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
        .expect_err("undefined symbol should fail");
    let msg = err.to_string();
    assert!(
        msg.contains("wgsl:6:"),
        "diagnostic should point to authored line 6, got: {msg}"
    );

    // Raw shader refusal text must match `wgsl_publish_refusal` verbatim (no `shader assembly error:` prefix).
    let mut big_ubo = String::from("struct Big { a: array<vec4<f32>, 5000> }\n@group(0) @binding(0) var<uniform> big: Big;\n@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n@fragment fn fs_main() -> @location(0) vec4<f32> { return big.a[0]; }\n");
    big_ubo.push('\n');
    let raw_refusal = wgsl_publish_refusal(&big_ubo);
    let auto_refusal = auto_wgsl_publish_refusal(&big_ubo);
    assert_eq!(auto_refusal, raw_refusal);
    if let Some(text) = auto_refusal {
        assert!(!text.starts_with("shader assembly error:"));
    }
}

#[test]
#[ignore = "regenerates third_party/nux/crates/nux-model3d/shaders/model3d_pbr.rstb"]
fn bake_model3d_pbr_rstb() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shaders_dir = manifest_dir.join("../nux-model3d/shaders");
    let wgsl_path = shaders_dir.join("model3d_pbr.wgsl");
    let rstb_path = shaders_dir.join("model3d_pbr.rstb");
    let source = std::fs::read_to_string(&wgsl_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", wgsl_path.display()));
    let rstb = scripted_resource_compiler::assemble_wgsl_publish_shader_artifact(&source)
        .expect("model3d_pbr.wgsl must compile cleanly for WebGPU, WebGL2, Metal, and Vulkan");
    assert_eq!(
        rstb_variant_targets(&rstb),
        vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13],
        "expected all 4 backends + binding maps + GLSL fixups"
    );
    // Prepend the 1-byte unsigned ShaderAsset envelope (`0u8`) expected by `decode_shader_asset_bytes`.
    let mut enveloped = Vec::with_capacity(1 + rstb.len());
    enveloped.push(0u8);
    enveloped.extend_from_slice(&rstb);
    std::fs::write(&rstb_path, &enveloped)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", rstb_path.display()));
    println!("Wrote {} ({} bytes)", rstb_path.display(), enveloped.len());
}

#[test]
#[ignore = "regenerates third_party/nux/crates/nux-render-api/shaders/css_filter.rstb"]
fn bake_css_filter_rstb() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let shaders_dir = std::env::var_os("CSS_FILTER_SHADER_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../third_party/nux/crates/nux-render-api/shaders"));
    let wgsl_path = shaders_dir.join("css_filter.wgsl");
    let rstb_path = shaders_dir.join("css_filter.rstb");
    let source = std::fs::read_to_string(&wgsl_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", wgsl_path.display()));
    let rstb = scripted_resource_compiler::assemble_wgsl_publish_shader_artifact(&source)
        .expect("css_filter.wgsl must compile cleanly for WebGPU, WebGL2, Metal, and Vulkan");
    assert_eq!(
        rstb_variant_targets(&rstb),
        vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13],
        "expected all 4 backends + binding maps + GLSL fixups"
    );
    let mut enveloped = Vec::with_capacity(1 + rstb.len());
    enveloped.push(0u8);
    enveloped.extend_from_slice(&rstb);
    std::fs::write(&rstb_path, &enveloped)
        .unwrap_or_else(|e| panic!("failed to write {}: {e}", rstb_path.display()));
    println!("Wrote {} ({} bytes)", rstb_path.display(), enveloped.len());
}

#[test]
fn fragment_only_raw_shader_with_custom_entry_stays_on_raw_path() {
    let raw_frag = r#"
@fragment
fn shade(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(uv, 0.0, 1.0);
}
"#;
    assert_eq!(detect_declarative_hook_kind(raw_frag), None);
}

#[test]
fn rejects_mismatched_stage_interpolation_non_float_frag_output_and_group2() {
    let bad_interp = r#"
struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) v: f32,
}
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    var out: Out;
    out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.v = f32(vid);
    return out;
}
@fragment
fn fs_main(@location(0) @interpolate(flat) v: f32) -> @location(0) vec4<f32> {
    return vec4<f32>(v, 0.0, 0.0, 1.0);
}
"#;
    let err = assemble_hook_wgsl_publish_artifact(
        bad_interp,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Custom,
    )
    .expect_err("mismatched interpolation must fail");
    assert!(err.to_string().contains("interpolation"), "unexpected error: {err}");

    let bad_output = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<u32> {
    return vec4<u32>(1u, 0u, 0u, 1u);
}
"#;
    let err2 = assemble_hook_wgsl_publish_artifact(
        bad_output,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("non-float fragment output must fail");
    assert!(err2.to_string().contains("vec4<f32>"), "unexpected error: {err2}");

    let bad_group2 = r#"
@group(2) @binding(0) var<uniform> extra: vec4<f32>;
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return extra;
}
"#;
    let err3 = assemble_hook_wgsl_publish_artifact(
        bad_group2,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("group 2 binding must fail");
    assert!(err3.to_string().contains("@group(2)"), "unexpected error: {err3}");
}

#[test]
fn multipass_two_pass_bloom_compiles_all_four_targets_and_emits_nxif_v2() {
    let wgsl = r#"
struct Inputs {
    /// default=0.8 range=0..2
    intensity: f32,
}

/// @pass extract scale=0.5
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    let glow = smoothstep(0.4, 0.9, nux_fbm2d(in.uv * 4.0 + vec2<f32>(nux.time, 0.0)));
    return vec4<f32>(vec3<f32>(0.2, 0.7, 1.0) * glow, 1.0);
}

/// @pass composite reads=extract
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let bloom = textureSample(extract, extract_sampler, in.uv);
    return vec4<f32>(vec3<f32>(0.05) + bloom.rgb * input.intensity, 1.0);
}
"#;

    assert_eq!(detect_declarative_hook_kind(wgsl), Some(ShaderHookKind::Surface));

    let browser = assemble_hook_wgsl_browser_artifacts(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("2-pass WGSL should compile for WebGPU and WebGL2");

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("2-pass WGSL should compile across all 4 targets (WebGPU, WebGL2, Metal, Vulkan)");

    assert_eq!(browser.interface, published.interface);
    assert_eq!(
        rstb_variant_targets(&published.rstb),
        vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13]
    );

    // Canonical validator reassembles both browser WebGPU and 10-target publish RSTBs byte-for-byte.
    validate_wgsl_shader_rstb(&browser.web_gpu_rstb)
        .expect("browser multi-pass WebGPU RSTB must validate canonically");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("publish 10-target multi-pass RSTB must validate canonically");

    // Auto-detection publish path produces identical bytes.
    let auto_rstb = assemble_auto_wgsl_publish_shader_artifact(wgsl)
        .expect("auto publish path must handle @pass shaders");
    assert_eq!(auto_rstb, published.rstb);

    let expected_passes = vec![
        ShaderPassSpec {
            name: "extract".to_owned(),
            scale: 0.5,
            entry_point: "fs_extract".to_owned(),
            reads: vec![],
        },
        ShaderPassSpec {
            name: "composite".to_owned(),
            scale: 1.0,
            entry_point: "fs_composite".to_owned(),
            reads: vec!["extract".to_owned()],
        },
    ];
    assert_eq!(published.interface.passes, expected_passes);
    assert!(published.interface.reads.uses_time);

    // Verify NXIF v2 wire encoding (version byte == 2) and lossless round-trip across all RSTBs.
    let nxif_bytes = encode_shader_interface(&published.interface).expect("encode NXIF v2");
    assert_eq!(&nxif_bytes[0..4], b"NXIF");
    assert_eq!(nxif_bytes[4], 2, "multi-pass shader must emit NXIF v2");
    assert_eq!(decode_shader_interface(&nxif_bytes), Some(published.interface.clone()));

    for rstb in [&browser.web_gpu_rstb, &browser.web_gl2_rstb, &published.rstb] {
        let decoded = extract_shader_interface_from_rstb(rstb)
            .expect("RSTB must carry decodable NXIF v2 section");
        assert_eq!(decoded.passes, expected_passes);
    }

    // Single-pass shader stays strictly on NXIF v1 (version byte == 1, empty passes).
    let single = reflect_hook_wgsl(
        "@fragment fn fs_main(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(in.uv, 0.0, 1.0); }",
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("single-pass reflects");
    assert!(single.passes.is_empty());
    let v1_bytes = encode_shader_interface(&single).expect("encode NXIF v1");
    assert_eq!(v1_bytes[4], 1, "single-pass shader must remain NXIF v1");
}

#[test]
fn multipass_custom_geometry_auto_injects_vs_quad_and_orders_reads_by_group0_slot() {
    // Pass 1 renders custom geometry via vs_main; passes 2 & 3 do post-processing via auto-injected vs_quad.
    // Pass 3 lists `reads=glow,scene` (reverse declaration order) and compiler canonicalizes `reads`
    // to ascending Group 0 texture binding order `["scene", "glow"]` to match runtime ORE binding order.
    let wgsl = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> NuxVert {
    var out: NuxVert;
    let p = vec2<f32>(f32(vid & 1u) * 2.0 - 1.0, f32((vid >> 1u) & 1u) * 2.0 - 1.0);
    out.pos = vec4<f32>(p, 0.5, 1.0);
    out.uv = p * 0.5 + 0.5;
    return out;
}

/// @pass scene
@fragment
fn fs_scene(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.8, 1.0);
}

/// @pass glow scale=0.5 reads=scene
@fragment
fn fs_glow(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(scene, scene_sampler, in.uv) * 0.5;
}

/// @pass composite reads=glow,scene
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(scene, scene_sampler, in.uv);
    let b = textureSample(glow, glow_sampler, in.uv);
    return a + b;
}
"#;

    let published = assemble_hook_wgsl_publish_artifact(
        wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Custom,
    )
    .expect("custom-geometry multi-pass shader must compile across all 4 backends");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("custom-geometry multi-pass RSTB must validate canonically");

    assert_eq!(published.interface.passes.len(), 3);
    assert_eq!(published.interface.passes[0].reads, Vec::<String>::new());
    assert_eq!(published.interface.passes[1].reads, vec!["scene"]);
    assert_eq!(
        published.interface.passes[2].reads,
        vec!["scene", "glow"],
        "reads must be canonicalized in ascending Group 0 texture slot order"
    );
}

#[test]
fn multipass_rejects_cycles_unknown_reads_unused_reads_and_unannotated_fragment() {
    let cyclic = r#"
/// @pass a reads=b
@fragment
fn fs_a(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(b, b_sampler, in.uv);
}
/// @pass b reads=a
@fragment
fn fs_b(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(a, a_sampler, in.uv);
}
"#;
    let err = assemble_hook_wgsl_publish_artifact(
        cyclic,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("cyclic @pass DAG must be rejected");
    assert!(err.to_string().contains("cyclic"), "got: {err}");

    let unknown_read = r#"
/// @pass main reads=missing_pass
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
"#;
    let err2 = assemble_hook_wgsl_publish_artifact(
        unknown_read,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("unknown read target must be rejected");
    assert!(err2.to_string().contains("unknown pass"), "got: {err2}");

    let unused_read = r#"
/// @pass extract
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
/// @pass composite reads=extract
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
"#;
    let err3 = assemble_hook_wgsl_publish_artifact(
        unused_read,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("declared read not sampled by entry point must be rejected");
    assert!(err3.to_string().contains("does not sample"), "got: {err3}");

    let unannotated = r#"
/// @pass extract
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
@fragment
fn fs_extra(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(1.0);
}
"#;
    let err4 = assemble_hook_wgsl_publish_artifact(
        unannotated,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("unannotated @fragment entry in multi-pass shader must be rejected");
    assert!(err4.to_string().contains("@pass"), "got: {err4}");
}

#[test]
fn multipass_pruned_time_stays_idle_and_multiline_signatures_and_distinct_samplers_work() {
    // 1. Pruned pass reads `nux.time`, while reachable passes are static -> `uses_time` must stay false!
    let pruned_time_wgsl = r#"
/// @pass dead_animated
@fragment
fn fs_dead(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(sin(nux.time), 0.0, 0.0, 1.0);
}

/// @pass base scale=0.5
@fragment
fn fs_base(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.25, 1.0);
}

/// @pass composite reads=base
@fragment
fn fs_composite
(
    in: NuxVert,
) -> @location(0) vec4<f32> {
    return textureSample(base, base_sampler, in.uv);
}
"#;
    let published = assemble_hook_wgsl_publish_artifact(
        pruned_time_wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("multiline signature and pruned pass should compile across all 4 targets");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("multiline + pruned pass RSTB must validate canonically");
    assert!(
        !published.interface.reads.uses_time,
        "pruned pass reading nux.time must not set uses_time on a static reachable graph"
    );
    assert_eq!(published.interface.passes.len(), 3);
    assert_eq!(published.interface.passes[2].entry_point, "fs_composite");

    // 2. Non-Quad downstream `@pass main reads=scene` is rejected so it can never select mesh `vs_main`.
    let bad_main_pass = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> NuxVert {
    var out: NuxVert;
    out.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    out.uv = vec2<f32>(f32(vid), 0.0);
    return out;
}

/// @pass scene
@fragment
fn fs_scene(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}

/// @pass main reads=scene
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(scene, scene_sampler, in.uv);
}
"#;
    let err = assemble_hook_wgsl_publish_artifact(
        bad_main_pass,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Custom,
    )
    .expect_err("downstream @pass main on custom geometry must be rejected");
    assert!(err.to_string().contains("vs_main"), "got: {err}");

    // 3. Multi-pass LayerEffect sampling both `nux_layer` and `nux_prev`:
    //    - reusing `nux_sampler` for both fails with a clear diagnostic naming `nux_prev_sampler`
    //    - using `nux_layer_sampler` + `nux_prev_sampler` compiles cleanly across all 4 backends!
    let shared_sampler_fx = r#"
/// @pass extract reads=nux_layer
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}

/// @pass composite reads=extract,nux_prev
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(extract, extract_sampler, in.uv);
    let b = textureSample(nux_prev, nux_sampler, in.uv);
    return mix(a, b, 0.5);
}
"#;
    let err_samp = assemble_hook_wgsl_publish_artifact(
        shared_sampler_fx,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect_err("reusing nux_sampler for both nux_layer and nux_prev must fail with actionable diagnostic");
    assert!(err_samp.to_string().contains("nux_prev_sampler"), "got: {err_samp}");

    let distinct_sampler_fx = r#"
/// @pass extract reads=nux_layer
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_layer_sampler, in.uv);
}

/// @pass composite reads=extract,nux_prev
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(extract, extract_sampler, in.uv);
    let b = textureSample(nux_prev, nux_prev_sampler, in.uv);
    return mix(a, b, 0.5);
}
"#;
    let fx_pub = assemble_hook_wgsl_publish_artifact(
        distinct_sampler_fx,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("distinct nux_layer_sampler + nux_prev_sampler must compile across all 4 targets");
    validate_wgsl_shader_rstb(&fx_pub.rstb)
        .expect("multi-pass LayerEffect with distinct samplers must validate canonically");
    assert!(fx_pub.interface.reads.uses_layer);
    assert!(fx_pub.interface.reads.uses_prev);
}

#[test]
fn multipass_per_pass_feedback_self_and_mutual_ping_pong_compile_and_validate() {
    // 1. 2-pass persistent simulation: `sim` reads `sim.prev` -> `sim_prev` / `sim_prev_sampler`;
    //    `display` reads `sim` -> `sim` / `sim_sampler`.
    let sim_wgsl = r#"
struct Inputs {
    /// default=0.96 range=0.8..0.999
    decay: f32,
    /// color default=#22eeff
    ink: vec4<f32>,
}

/// @pass sim reads=sim.prev
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    let prev = textureSample(sim_prev, sim_prev_sampler, in.uv);
    let ptr = vec2<f32>(nux.pointer_x / max(nux.width, 1.0), nux.pointer_y / max(nux.height, 1.0));
    let brush = smoothstep(0.08, 0.0, length(in.uv - ptr)) * nux.pointer_down;
    let accum = max(prev.rgb * input.decay, input.ink.rgb * brush);
    return vec4<f32>(accum, 1.0);
}

/// @pass display reads=sim
@fragment
fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    let state = textureSample(sim, sim_sampler, in.uv);
    return vec4<f32>(state.rgb, 1.0);
}
"#;

    let browser = assemble_hook_wgsl_browser_artifacts(
        sim_wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("2-pass per-pass feedback shader must compile for WebGPU and WebGL2");
    let published = assemble_hook_wgsl_publish_artifact(
        sim_wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("2-pass per-pass feedback shader must compile across all 4 backends");

    assert_eq!(browser.interface, published.interface);
    assert_eq!(
        rstb_variant_targets(&published.rstb),
        vec![0, 16, 1, 11, 14, 15, 2, 10, 5, 13]
    );
    validate_wgsl_shader_rstb(&browser.web_gpu_rstb)
        .expect("browser per-pass feedback WebGPU RSTB must validate canonically");
    validate_wgsl_shader_rstb(&published.rstb)
        .expect("publish per-pass feedback RSTB must validate canonically");

    assert_eq!(published.interface.passes.len(), 2);
    assert_eq!(published.interface.passes[0].name, "sim");
    assert_eq!(published.interface.passes[0].reads, vec!["sim.prev"]);
    assert_eq!(published.interface.passes[1].name, "display");
    assert_eq!(published.interface.passes[1].reads, vec!["sim"]);
    assert!(published.interface.uses_feedback());
    assert!(published.interface.reads.uses_prev);
    assert!(published.interface.reads.uses_pointer);

    let plan = published.interface.plan_passes().expect("plan passes");
    assert_eq!(plan.execution_order, vec![0, 1]);
    assert!(plan.pruned_indices.is_empty());
    assert_eq!(plan.feedback_passes, vec![0]);
    assert!(plan.has_any_feedback());

    // Verify lossless NXIF v2 round-trip through RSTB section 129.
    let decoded = extract_shader_interface_from_rstb(&published.rstb)
        .expect("RSTB must carry decodable NXIF v2 section");
    assert_eq!(decoded, published.interface);

    // 2. Mutual ping-pong (`a reads=b.prev`, `b reads=a.prev`) + combined same-frame & prev read ordering.
    let mutual_wgsl = r#"
/// @pass a reads=b.prev
@fragment
fn fs_a(in: NuxVert) -> @location(0) vec4<f32> {
    let prev_b = textureSample(b_prev, b_prev_sampler, in.uv);
    return vec4<f32>(prev_b.rgb * 0.9 + vec3<f32>(0.05, 0.0, 0.0), 1.0);
}

/// @pass b reads=a.prev,a
@fragment
fn fs_b(in: NuxVert) -> @location(0) vec4<f32> {
    let cur_a = textureSample(a, a_sampler, in.uv);
    let old_a = textureSample(a_prev, a_prev_sampler, in.uv);
    return mix(cur_a, old_a, 0.5);
}
"#;
    let mutual_pub = assemble_hook_wgsl_publish_artifact(
        mutual_wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("mutual ping-pong per-pass feedback shader must compile across all 4 backends");
    validate_wgsl_shader_rstb(&mutual_pub.rstb)
        .expect("mutual ping-pong RSTB must validate canonically");
    assert_eq!(mutual_pub.interface.passes[0].reads, vec!["b.prev"]);
    // `a` is allocated before `a_prev` in Group 0, so `reads` canonicalizes to `["a", "a.prev"]`.
    assert_eq!(mutual_pub.interface.passes[1].reads, vec!["a", "a.prev"]);
    let mutual_plan = mutual_pub.interface.plan_passes().expect("plan mutual");
    assert_eq!(mutual_plan.execution_order, vec![0, 1]);
    assert_eq!(mutual_plan.feedback_passes, vec![0, 1]);
    assert!(mutual_pub.interface.uses_feedback());

    // 3. Dead-pass pruning: unreachable `dead reads=dead.prev` is pruned and does NOT set uses_feedback!
    let dead_fb_wgsl = r#"
/// @pass dead reads=dead.prev
@fragment
fn fs_dead(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(dead_prev, dead_prev_sampler, in.uv);
}

/// @pass display
@fragment
fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.5, 1.0);
}
"#;
    let dead_pub = assemble_hook_wgsl_publish_artifact(
        dead_fb_wgsl,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("shader with pruned feedback pass should compile cleanly");
    validate_wgsl_shader_rstb(&dead_pub.rstb)
        .expect("pruned feedback pass RSTB must validate canonically");
    let dead_plan = dead_pub.interface.plan_passes().expect("plan dead");
    assert_eq!(dead_plan.execution_order, vec![1]);
    assert_eq!(dead_plan.pruned_indices, vec![0]);
    assert!(dead_plan.feedback_passes.is_empty());
    assert!(!dead_pub.interface.uses_feedback());
    assert!(!dead_pub.interface.reads.uses_prev);
}

#[test]
fn multipass_per_pass_feedback_rejects_invalid_targets_and_collisions() {
    let cases: &[(&str, &str)] = &[
        (
            "empty .prev target",
            r#"
/// @pass sim reads=.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "nux_layer.prev",
            r#"
/// @pass sim reads=nux_layer.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "nux_prev.prev",
            r#"
/// @pass sim reads=nux_prev.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "unknown pass .prev",
            r#"
/// @pass sim reads=ghost.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "duplicate .prev read",
            r#"
/// @pass sim reads=sim.prev,sim.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim_prev, sim_prev_sampler, in.uv);
}
"#,
        ),
        (
            "pass name containing dot",
            r#"
/// @pass sim.v1
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "collision with pass literally named sim_prev",
            r#"
/// @pass sim reads=sim.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim_prev, sim_prev_sampler, in.uv);
}
/// @pass sim_prev reads=sim
@fragment fn fs_sim_prev(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim, sim_sampler, in.uv);
}
"#,
        ),
        (
            "declared sim.prev not sampled",
            r#"
/// @pass sim reads=sim.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }
"#,
        ),
        (
            "sampling sim_prev without declaring reads=sim.prev",
            r#"
/// @pass sim reads=sim.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim_prev, sim_prev_sampler, in.uv);
}
/// @pass display reads=sim
@fragment fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(sim, sim_sampler, in.uv);
    let b = textureSample(sim_prev, sim_prev_sampler, in.uv);
    return a + b;
}
"#,
        ),
        (
            "reusing sim_sampler for both sim and sim_prev",
            r#"
/// @pass sim reads=sim.prev
@fragment fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim_prev, sim_sampler, in.uv);
}
/// @pass display reads=sim
@fragment fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim, sim_sampler, in.uv);
}
"#,
        ),
    ];

    for (label, wgsl) in cases {
        let res = assemble_hook_wgsl_publish_artifact(
            wgsl,
            ShaderHookKind::Surface,
            ShaderGeometryKind::Quad,
        );
        assert!(res.is_err(), "case '{label}' should be rejected");
    }
}

#[test]
fn per_platform_rstb_slicing_shrinks_real_hook_and_raw_shaders_and_preserves_nxif() {
    use scripted_resource_compiler::{
        RstbTargetProfile, assemble_wgsl_publish_shader_artifact, slice_enveloped_rstb, slice_rstb,
    };

    let aurora_hook = r#"
struct Inputs {
    /// default=1.2 range=0.1..4.0
    speed: f32,
    /// color default=#6366f1
    primary: vec4<f32>,
    /// color default=#ec4899
    accent: vec4<f32>,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let t = nux.time * input.speed;
    let wave = 0.5 + 0.5 * sin(in.uv.x * 6.28318 + t + nux_fbm2d(in.uv * 4.0 + vec2<f32>(t * 0.2, 0.0)));
    let col = mix(input.primary.rgb, input.accent.rgb, wave);
    return vec4<f32>(col, 1.0);
}
"#;
    let published = assemble_hook_wgsl_publish_artifact(
        aurora_hook,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("aurora hook shader must compile");

    let mut enveloped = Vec::with_capacity(1 + published.rstb.len());
    enveloped.push(0);
    enveloped.extend_from_slice(&published.rstb);

    let all = slice_enveloped_rstb(&enveloped, RstbTargetProfile::All).unwrap();
    assert_eq!(all, enveloped, "All profile must preserve canonical enveloped bytes");

    let apple = slice_enveloped_rstb(&enveloped, RstbTargetProfile::AppleMetal).unwrap();
    let android = slice_enveloped_rstb(&enveloped, RstbTargetProfile::AndroidVulkan).unwrap();
    let web = slice_enveloped_rstb(&enveloped, RstbTargetProfile::Web).unwrap();

    // Verify exact target sets per profile.
    assert_eq!(rstb_variant_targets(&apple[1..]), vec![2, 10]);
    assert_eq!(rstb_variant_targets(&android[1..]), vec![5, 13]);
    assert_eq!(rstb_variant_targets(&web[1..]), vec![0, 16, 1, 11, 14, 15]);

    // Canonical WGSL validator accepts the 6-target Web slice and rejects tampered Web slices.
    validate_wgsl_shader_rstb(&web[1..]).expect("canonical hook Web slice must validate");
    let mut tampered_web = web[1..].to_vec();
    let last = tampered_web.len() - 1;
    tampered_web[last] ^= 0xff;
    assert!(
        validate_wgsl_shader_rstb(&tampered_web).is_err(),
        "tampered hook Web slice must be rejected"
    );

    // Verify NXIF reflection survives every platform slice losslessly.
    for (label, sliced) in [("apple", &apple), ("android", &android), ("web", &web)] {
        assert_eq!(sliced[0], 0, "{label} must keep unsigned envelope prefix");
        let iface = extract_shader_interface_from_rstb(&sliced[1..])
            .unwrap_or_else(|| panic!("{label} slice missing decodable NXIF"));
        assert_eq!(iface, published.interface, "{label} NXIF must match original");
    }

    // Real hook shaders should shrink substantially when sliced to single native backends.
    assert!(
        apple.len() * 2 < enveloped.len(),
        "expected AppleMetal slice ({}) to be < 50% of full ({})",
        apple.len(),
        enveloped.len()
    );
    assert!(
        android.len() * 2 < enveloped.len(),
        "expected AndroidVulkan slice ({}) to be < 50% of full ({})",
        android.len(),
        enveloped.len()
    );
    assert!(
        web.len() < enveloped.len(),
        "expected Web slice ({}) to be smaller than full ({})",
        web.len(),
        enveloped.len()
    );

    // Raw canvas shader (no NXIF) slices cleanly across all profiles too.
    let raw_wgsl = include_str!("../fixtures/ubo_triangle.wgsl");
    let raw_rstb = assemble_wgsl_publish_shader_artifact(raw_wgsl).unwrap();
    let raw_apple = slice_rstb(&raw_rstb, RstbTargetProfile::AppleMetal).unwrap();
    let raw_android = slice_rstb(&raw_rstb, RstbTargetProfile::AndroidVulkan).unwrap();
    let raw_web = slice_rstb(&raw_rstb, RstbTargetProfile::Web).unwrap();
    assert_eq!(rstb_variant_targets(&raw_apple), vec![2, 10]);
    assert_eq!(rstb_variant_targets(&raw_android), vec![5, 13]);
    assert_eq!(rstb_variant_targets(&raw_web), vec![0, 16, 1, 11, 14, 15]);
    assert!(extract_shader_interface_from_rstb(&raw_apple).is_none());
    validate_wgsl_shader_rstb(&raw_web).expect("canonical raw Web slice must validate");
    let mut tampered_raw_web = raw_web.clone();
    let last = tampered_raw_web.len() - 1;
    tampered_raw_web[last] ^= 0xff;
    assert!(
        validate_wgsl_shader_rstb(&tampered_raw_web).is_err(),
        "tampered raw Web slice must be rejected"
    );

    // Fail-closed checks: signed envelope, truncated, missing required target.
    let mut signed = vec![0x80];
    signed.extend(std::iter::repeat_n(0x55, 64));
    signed.extend_from_slice(&published.rstb);
    assert!(slice_enveloped_rstb(&signed, RstbTargetProfile::AppleMetal).is_err());
    assert!(slice_enveloped_rstb(&apple, RstbTargetProfile::AndroidVulkan).is_err());
    assert!(slice_enveloped_rstb(&enveloped[..12], RstbTargetProfile::Web).is_err());

    // Appending a >1 MiB comment produces an oversized WGSL module that fails at compile time
    // across all assembly entry points (matching Metal's 1 MiB module limit).
    let mut padded_hook = String::from(aurora_hook);
    padded_hook.push_str("\n// ");
    padded_hook.push_str(&"a".repeat(1024 * 1024 + 64));
    padded_hook.push('\n');
    let err = assemble_hook_wgsl_publish_artifact(
        &padded_hook,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect_err("hook shader exceeding 1 MiB WGSL module limit must be rejected at compile time");
    assert!(
        err.to_string().contains("1048576"),
        "expected module size diagnostic, got: {err}"
    );
}

#[test]
fn nux_noise2d_and_fbm2d_specialize_2d_noise_bit_exact() {
    let wgsl = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let n = nux_noise2d(in.uv * 4.0);
    let f = nux_fbm2d(in.uv * 6.0);
    return vec4<f32>(n * 0.5 + 0.5, f * 0.5 + 0.5, 0.0, 1.0);
}
"#;
    let published =
        assemble_hook_wgsl_publish_artifact(wgsl, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
            .expect("compile 2d noise + fbm2d shader");
    validate_wgsl_shader_rstb(&published.rstb).expect("valid RSTB v4");
    assert!(
        published
            .rstb
            .windows(b"nux_grad2".len())
            .any(|w| w == b"nux_grad2"),
        "expected specialized 4-corner nux_grad2 in compiled shader artifact"
    );
    assert!(
        !published
            .rstb
            .windows(b"return nux_noise3d(vec3<f32>(p, 0.0))".len())
            .any(|w| w == b"return nux_noise3d(vec3<f32>(p, 0.0))"),
        "nux_noise2d must not delegate to 8-corner 3D nux_noise3d"
    );
    // Verify nux_grad2(h, px, py) and 4-corner nux_noise2d(p) are algebraically bit-exact
    // with the full 3D nux_grad3(h, [px, py, 0.0]) and 8-corner nux_noise3d([p.x, p.y, 0.0]).
    let nux_rotl = |x: u32, k: u32| -> u32 { x.rotate_left(k) };
    let nux_hash = |x: u32, y: u32, z: u32| -> u32 {
        let mut a: u32 = 0xdead_beefu32.wrapping_add(13).wrapping_add(x);
        let mut b: u32 = 0xdead_beefu32.wrapping_add(13).wrapping_add(y);
        let mut c: u32 = 0xdead_beefu32.wrapping_add(13).wrapping_add(z);
        c = (c ^ b).wrapping_sub(nux_rotl(b, 14));
        a = (a ^ c).wrapping_sub(nux_rotl(c, 11));
        b = (b ^ a).wrapping_sub(nux_rotl(a, 25));
        c = (c ^ b).wrapping_sub(nux_rotl(b, 16));
        a = (a ^ c).wrapping_sub(nux_rotl(c, 4));
        b = (b ^ a).wrapping_sub(nux_rotl(a, 14));
        c = (c ^ b).wrapping_sub(nux_rotl(b, 24));
        c
    };
    let nux_grad3 = |h_in: u32, p: [f32; 3]| -> f32 {
        let h = h_in & 15;
        let u = if h < 8 { p[0] } else { p[1] };
        let v = if h < 4 {
            p[1]
        } else if h == 12 || h == 14 {
            p[0]
        } else {
            p[2]
        };
        let su = if (h & 1) != 0 { -u } else { u };
        let sv = if (h & 2) != 0 { -v } else { v };
        su + sv
    };
    let nux_grad2 = |h_in: u32, px: f32, py: f32| -> f32 {
        let h = h_in & 15;
        let u = if h < 8 { px } else { py };
        let v = if h < 4 {
            py
        } else if h == 12 || h == 14 {
            px
        } else {
            0.0
        };
        let su = if (h & 1) != 0 { -u } else { u };
        let sv = if (h & 2) != 0 { -v } else { v };
        su + sv
    };
    for h in 0..32u32 {
        for &(px, py) in &[(0.0f32, 0.0f32), (0.37, -0.81), (-0.99, 0.12), (1.0, -1.0)] {
            assert_eq!(
                nux_grad2(h, px, py).to_bits(),
                nux_grad3(h, [px, py, 0.0]).to_bits(),
                "grad mismatch at h={h} ({px}, {py})"
            );
        }
    }
    let mix = |a: f32, b: f32, t: f32| -> f32 { a + (b - a) * t };
    let nux_noise3d = |p: [f32; 3]| -> f32 {
        let cell = [p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32];
        let f = [
            p[0] - p[0].floor(),
            p[1] - p[1].floor(),
            p[2] - p[2].floor(),
        ];
        let quintic = |v: f32| v * v * v * (v * (v * 6.0 - 15.0) + 10.0);
        let t = [quintic(f[0]), quintic(f[1]), quintic(f[2])];
        let (x0, x1) = (cell[0] as u32, cell[0].wrapping_add(1) as u32);
        let (y0, y1) = (cell[1] as u32, cell[1].wrapping_add(1) as u32);
        let (z0, z1) = (cell[2] as u32, cell[2].wrapping_add(1) as u32);
        let c00 = mix(
            nux_grad3(nux_hash(x0, y0, z0), f),
            nux_grad3(nux_hash(x1, y0, z0), [f[0] - 1.0, f[1], f[2]]),
            t[0],
        );
        let c10 = mix(
            nux_grad3(nux_hash(x0, y1, z0), [f[0], f[1] - 1.0, f[2]]),
            nux_grad3(nux_hash(x1, y1, z0), [f[0] - 1.0, f[1] - 1.0, f[2]]),
            t[0],
        );
        let c0 = mix(c00, c10, t[1]);
        let c01 = mix(
            nux_grad3(nux_hash(x0, y0, z1), [f[0], f[1], f[2] - 1.0]),
            nux_grad3(nux_hash(x1, y0, z1), [f[0] - 1.0, f[1], f[2] - 1.0]),
            t[0],
        );
        let c11 = mix(
            nux_grad3(nux_hash(x0, y1, z1), [f[0], f[1] - 1.0, f[2] - 1.0]),
            nux_grad3(nux_hash(x1, y1, z1), [f[0] - 1.0, f[1] - 1.0, f[2] - 1.0]),
            t[0],
        );
        let c1 = mix(c01, c11, t[1]);
        0.982 * mix(c0, c1, t[2])
    };
    let nux_noise2d = |p: [f32; 2]| -> f32 {
        let cell = [p[0].floor() as i32, p[1].floor() as i32];
        let f = [p[0] - p[0].floor(), p[1] - p[1].floor()];
        let quintic = |v: f32| v * v * v * (v * (v * 6.0 - 15.0) + 10.0);
        let t = [quintic(f[0]), quintic(f[1])];
        let (x0, x1) = (cell[0] as u32, cell[0].wrapping_add(1) as u32);
        let (y0, y1) = (cell[1] as u32, cell[1].wrapping_add(1) as u32);
        let c00 = mix(
            nux_grad2(nux_hash(x0, y0, 0), f[0], f[1]),
            nux_grad2(nux_hash(x1, y0, 0), f[0] - 1.0, f[1]),
            t[0],
        );
        let c10 = mix(
            nux_grad2(nux_hash(x0, y1, 0), f[0], f[1] - 1.0),
            nux_grad2(nux_hash(x1, y1, 0), f[0] - 1.0, f[1] - 1.0),
            t[0],
        );
        0.982 * mix(c00, c10, t[1])
    };
    for &(px, py) in &[
        (0.0f32, 0.0f32),
        (0.37, -0.81),
        (-3.25, 7.91),
        (12.5, -19.25),
        (0.5, 0.5),
    ] {
        assert_eq!(
            nux_noise2d([px, py]).to_bits(),
            nux_noise3d([px, py, 0.0]).to_bits(),
            "noise2d vs noise3d(z=0) mismatch at ({px}, {py})"
        );
    }
}

#[test]
fn procedurals_prelude_emits_only_referenced_helpers_and_transitive_deps() {
    let contains = |haystack: &[u8], needle: &[u8]| {
        haystack.windows(needle.len()).any(|w| w == needle)
    };

    // 1. Minimal Material3d shader referencing zero procedural helpers omits all
    //    `NUX_PROCEDURALS_PRELUDE` functions from both expanded WGSL and Metal MSL.
    let no_proc_mat = r#"
/// @hook material3d double_sided
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var m = nux_pbr_default(f);
    m.albedo = vec3<f32>(0.2, 0.4, 0.8);
    m.roughness = 0.35;
    return m;
}
"#;
    let published_no_proc = assemble_hook_wgsl_publish_artifact(
        no_proc_mat,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("lit Material3d without procedurals must compile on all 4 backends");
    assert!(
        validate_wgsl_shader_rstb(&published_no_proc.rstb).is_ok(),
        "lit Material3d without procedurals must pass canonical publish validation"
    );
    for omitted in [
        b"nux_noise3d".as_slice(),
        b"nux_noise2d".as_slice(),
        b"nux_fbm2d".as_slice(),
        b"nux_voronoi2d".as_slice(),
        b"nux_hash".as_slice(),
        b"nux_rotl".as_slice(),
        b"nux_srgb_to_linear".as_slice(),
    ] {
        assert!(
            !contains(&published_no_proc.rstb, omitted),
            "unused procedural helper '{}' must not bloat compiled RSTB/MSL",
            std::str::from_utf8(omitted).unwrap()
        );
    }

    // 2. Shader calling `nux_voronoi2d` + `nux_srgb_to_linear` + `NUX_TAU` emits
    //    their exact transitive dependencies (`nux_random3`, `nux_random`, `nux_hash`,
    //    `nux_rotl`, `nux_srgb_channel_to_linear`) while still omitting `nux_noise3d`/`nux_fbm2d`.
    let voronoi_mat = r#"
/// @hook material3d double_sided
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var m = nux_pbr_default(f);
    let v = nux_voronoi2d(f.uv * NUX_TAU);
    m.albedo = nux_srgb_to_linear(vec3<f32>(v.x, v.y, 0.5));
    return m;
}
"#;
    let published_voronoi = assemble_hook_wgsl_publish_artifact(
        voronoi_mat,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("voronoi Material3d must compile with transitive procedural dependencies");
    assert!(validate_wgsl_shader_rstb(&published_voronoi.rstb).is_ok());
    assert!(contains(&published_voronoi.rstb, b"nux_voronoi2d"));
    assert!(contains(&published_voronoi.rstb, b"nux_random3"));
    assert!(contains(&published_voronoi.rstb, b"nux_srgb_channel_to_linear"));
    assert!(!contains(&published_voronoi.rstb, b"nux_noise3d"));
    assert!(!contains(&published_voronoi.rstb, b"nux_fbm2d"));
}

#[test]
fn material3d_unlit_fast_path_strips_pbr_and_preserves_lit_contracts() {
    let contains = |haystack: &[u8], needle: &[u8]| {
        haystack.windows(needle.len()).any(|w| w == needle)
    };

    // 1. Pure `nux_unlit` Material3d omits PBR lighting, shadow PCF, and the 5 PBR
    //    texture fetches while staying valid across all 4 backends + canonical validation.
    let pure_unlit = r#"
/// @hook material3d unlit double_sided alpha=add
struct Inputs {
    phase: f32,
}
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let glow = 0.5 + 0.5 * sin(f.uv.x * 6.283185 + input.phase);
    return nux_unlit(vec3<f32>(0.2, 0.6, 1.0) * glow, 1.0);
}
"#;
    let unlit_pub = assemble_hook_wgsl_publish_artifact(
        pure_unlit,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("pure unlit Material3d must compile on all 4 backends");
    assert!(
        validate_wgsl_shader_rstb(&unlit_pub.rstb).is_ok(),
        "pure unlit Material3d must pass canonical validation"
    );
    assert!(unlit_pub.interface.material_flags.unlit);
    assert!(!unlit_pub.interface.material_flags.reads_shadow);
    for omitted in [
        b"_nux_eval_light".as_slice(),
        b"_nux_sample_shadow".as_slice(),
        b"nux_pbr_default".as_slice(),
        b"nux_base_color_tex".as_slice(),
        b"nux_noise3d".as_slice(),
    ] {
        assert!(
            !contains(&unlit_pub.rstb, omitted),
            "pure unlit Material3d must omit '{}'",
            std::str::from_utf8(omitted).unwrap()
        );
    }

    // 2. Tainted `nux_unlit` (overwriting `.unlit = 0.0`), manual `NuxMaterialOut(...)`
    //    construction, and `@hook material3d unlit` with `nux_pbr_default` must ALL
    //    preserve the full lit PBR shading path.
    let tainted_unlit = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var m = nux_unlit(vec3<f32>(1.0, 0.5, 0.2), 1.0);
    m.unlit = 0.0;
    return m;
}
"#;
    let tainted_pub = assemble_hook_wgsl_publish_artifact(
        tainted_unlit,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("tainted unlit Material3d must compile");
    assert!(validate_wgsl_shader_rstb(&tainted_pub.rstb).is_ok());
    assert!(!tainted_pub.interface.material_flags.unlit);
    assert!(contains(&tainted_pub.rstb, b"_nux_eval_light"));
    assert!(!contains(&tainted_pub.rstb, b"nux_pbr_default"));

    let manual_struct = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    return NuxMaterialOut(
        vec3<f32>(0.8, 0.2, 0.1),
        1.0,
        0.5,
        0.4,
        vec3<f32>(0.0),
        normalize(f.world_normal),
        1.0,
        0.0,
    );
}
"#;
    let manual_pub = assemble_hook_wgsl_publish_artifact(
        manual_struct,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("manual NuxMaterialOut Material3d must compile");
    assert!(validate_wgsl_shader_rstb(&manual_pub.rstb).is_ok());
    assert!(contains(&manual_pub.rstb, b"_nux_eval_light"));

    let directive_with_pbr = r#"
/// @hook material3d unlit double_sided
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    return nux_pbr_default(f);
}
"#;
    let directive_pub = assemble_hook_wgsl_publish_artifact(
        directive_with_pbr,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("directive unlit with nux_pbr_default must compile");
    assert!(validate_wgsl_shader_rstb(&directive_pub.rstb).is_ok());
    assert!(contains(&directive_pub.rstb, b"_nux_eval_light"));
    assert!(contains(&directive_pub.rstb, b"nux_pbr_default"));

    // Block comments without adjacent whitespace must still preserve WGSL token
    // boundaries when detecting procedural helpers, `nux_pbr_default`, and `.unlit`.
    let comment_delimited_pbr = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let n = /* noise */nux_noise2d(f.uv * 4.0);
    var m = /* default */nux_pbr_default(f);
    m.albedo = m.albedo * (0.5 + 0.5 * n);
    return/* final */m;
}
"#;
    let comment_pbr_pub = assemble_hook_wgsl_publish_artifact(
        comment_delimited_pbr,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("block-comment-delimited nux_pbr_default + nux_noise2d must compile");
    assert!(validate_wgsl_shader_rstb(&comment_pbr_pub.rstb).is_ok());
    assert!(contains(&comment_pbr_pub.rstb, b"nux_pbr_default"));
    assert!(contains(&comment_pbr_pub.rstb, b"nux_noise2d"));
    assert!(contains(&comment_pbr_pub.rstb, b"_nux_eval_light"));

    let comment_delimited_unlit_mut = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) ->/* ret */NuxMaterialOut {
    var m = /* make */nux_unlit(vec3<f32>(1.0, 0.0, 0.0), 1.0);
    m./* override */unlit = 0.0;
    return m;
}
"#;
    let comment_unlit_mut_pub = assemble_hook_wgsl_publish_artifact(
        comment_delimited_unlit_mut,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("block-comment-delimited .unlit mutation must compile");
    assert!(validate_wgsl_shader_rstb(&comment_unlit_mut_pub.rstb).is_ok());
    assert!(contains(&comment_unlit_mut_pub.rstb, b"_nux_eval_light"));

    // Directly referencing internal Material3D prelude helpers such as
    // `_nux_sample_shadow` or `_nux_transform_uv` from an unlit hook must
    // preserve their definitions and bindings.
    let direct_shadow_helper = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let s = _nux_sample_shadow(f.world_pos);
    return nux_unlit(vec3<f32>(s, s, s), 1.0);
}
"#;
    let direct_shadow_pub = assemble_hook_wgsl_publish_artifact(
        direct_shadow_helper,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("unlit hook directly calling _nux_sample_shadow must compile");
    assert!(validate_wgsl_shader_rstb(&direct_shadow_pub.rstb).is_ok());
    assert!(contains(&direct_shadow_pub.rstb, b"_nux_sample_shadow"));

    let direct_uv_helper = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let uv = _nux_transform_uv(f.uv, vec4<f32>(0.0, 0.0, 1.0, 1.0), 0.0);
    return nux_unlit(vec3<f32>(uv.x, uv.y, 0.0), 1.0);
}
"#;
    let direct_uv_pub = assemble_hook_wgsl_publish_artifact(
        direct_uv_helper,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("unlit hook directly calling _nux_transform_uv must compile");
    assert!(validate_wgsl_shader_rstb(&direct_uv_pub.rstb).is_ok());
    assert!(contains(&direct_uv_pub.rstb, b"_nux_transform_uv"));

    let direct_em_and_ggx = r#"
/// @hook material3d
fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    let em = _nux_em_sample.rgb;
    let lin = _nux_pbr_srgb_to_linear(em);
    let d = _nux_ggx_distribution(0.5, 0.4);
    let fres = _nux_schlick_fresnel(0.5, vec3<f32>(0.04));
    let g = _nux_smith_g1(0.5, 0.25);
    return nux_unlit(lin + fres * (d * g), 1.0);
}
"#;
    let direct_em_and_ggx_pub = assemble_hook_wgsl_publish_artifact(
        direct_em_and_ggx,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("unlit hook directly referencing _nux_em_sample/_nux_ggx_distribution must compile");
    assert!(validate_wgsl_shader_rstb(&direct_em_and_ggx_pub.rstb).is_ok());
    assert!(contains(&direct_em_and_ggx_pub.rstb, b"_nux_em_sample"));
    assert!(contains(&direct_em_and_ggx_pub.rstb, b"_nux_ggx_distribution"));

    // Unicode WGSL blankspace (e.g. U+200E) between `.` and `unlit` must still
    // be recognized as a `.unlit` override so lighting is preserved.
    let unicode_ws_unlit = "/// @hook material3d\nfn fs_material(f: NuxFrag3d) -> NuxMaterialOut {\n    var m = nux_unlit(vec3<f32>(1.0, 0.0, 0.0), 1.0);\n    m.\u{200E}unlit = 0.0;\n    return m;\n}\n";
    let unicode_ws_pub = assemble_hook_wgsl_publish_artifact(
        unicode_ws_unlit,
        ShaderHookKind::Material3d,
        ShaderGeometryKind::Quad,
    )
    .expect("WGSL Unicode Pattern_White_Space before unlit must compile");
    assert!(validate_wgsl_shader_rstb(&unicode_ws_pub.rstb).is_ok());
    assert!(contains(&unicode_ws_pub.rstb, b"_nux_eval_light"));
}

#[test]
fn layer_effect_subrect_rewriting_reflection_and_fallbacks() {
    // 1. Standard `textureSample(nux_layer, ...)` rewrites through `_nux_layer_uv`,
    //    sets `supports_layer_subrect = true`, preserves `uses_time = false`, and
    //    passes canonical 4-backend publish + reassembly validation.
    let basic = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let a = textureSample(nux_layer, nux_sampler, in.uv + vec2<f32>(0.02, 0.0));
    let b = textureSampleLevel(nux_layer, nux_sampler, in.uv, 0.0);
    return (a + b) * 0.5;
}
"#;
    let basic_pub = assemble_hook_wgsl_publish_artifact(
        basic,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("basic LayerEffect must compile across all 4 targets");
    assert!(basic_pub.interface.reads.uses_layer);
    assert!(basic_pub.interface.reads.supports_layer_subrect);
    assert!(
        !basic_pub.interface.reads.uses_time,
        "_nux_layer_uv must not falsely mark uses_time"
    );
    assert!(
        !basic_pub.interface.reads.uses_pointer,
        "_nux_layer_uv must not falsely mark uses_pointer"
    );
    assert!(validate_wgsl_shader_rstb(&basic_pub.rstb).is_ok());

    // 2. `textureSampleGrad` rewrites coordinates AND derivatives cleanly.
    let grad_wgsl = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSampleGrad(nux_layer, nux_sampler, in.uv, dpdx(in.uv), dpdy(in.uv));
}
"#;
    let grad_pub = assemble_hook_wgsl_publish_artifact(
        grad_wgsl,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("textureSampleGrad LayerEffect must compile");
    assert!(grad_pub.interface.reads.supports_layer_subrect);
    assert!(validate_wgsl_shader_rstb(&grad_pub.rstb).is_ok());

    // 3. Multi-pass `@pass` reading `nux_layer` sets `supports_layer_subrect = true`
    //    while leaving named pass sampling untouched.
    let multipass = r#"
/// @pass extract reads=nux_layer
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_layer_sampler, in.uv);
}
/// @pass composite reads=extract,nux_layer
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let e = textureSample(extract, extract_sampler, in.uv);
    let l = textureSample(nux_layer, nux_layer_sampler, in.uv);
    return (e + l) * 0.5;
}
"#;
    let mp_pub = assemble_hook_wgsl_publish_artifact(
        multipass,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("multi-pass LayerEffect must compile");
    assert!(mp_pub.interface.reads.supports_layer_subrect);
    assert!(validate_wgsl_shader_rstb(&mp_pub.rstb).is_ok());

    // 4. Shaders using `textureDimensions(nux_layer)`, `textureLoad(nux_layer, ...)`,
    //    or 4-arg constant texel offset must safely disable `supports_layer_subrect`
    //    and still compile cleanly.
    for fallback_wgsl in [
        r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(nux_layer));
    return textureSample(nux_layer, nux_sampler, in.uv + vec2<f32>(1.0 / dims.x, 0.0));
}
"#,
        r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let px = textureLoad(nux_layer, vec2<i32>(0, 0), 0);
    return (px + textureSample(nux_layer, nux_sampler, in.uv)) * 0.5;
}
"#,
        r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv, vec2<i32>(1, 0));
}
"#,
    ] {
        let fb = assemble_hook_wgsl_publish_artifact(
            fallback_wgsl,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
        )
        .expect("fallback LayerEffect shader must still compile");
        assert!(fb.interface.reads.uses_layer);
        assert!(
            !fb.interface.reads.supports_layer_subrect,
            "fallback LayerEffect must keep supports_layer_subrect = false"
        );
        assert!(validate_wgsl_shader_rstb(&fb.rstb).is_ok());
    }

    // 5. Invalid LayerEffect WGSL retains exact authored line number in diagnostics,
    //    including when multi-byte UTF-8 emojis follow a rewritten `nux_layer` sample
    //    (Codex P2 regression: must not slice inside a UTF-8 char boundary).
    let bad_wgsl = "@fragment\nfn fs_main(in: NuxVert) -> @location(0) vec4<f32> {\n    let a = textureSample(nux_layer, nux_sampler, in.uv);\n    return bad + a; // 🌎🌎🌎🌎\n}\n";
    let err = reflect_hook_wgsl(bad_wgsl, ShaderHookKind::LayerEffect, ShaderGeometryKind::Quad)
        .expect_err("bad identifier must fail validation without panicking");
    assert!(
        err.to_string().contains("wgsl:4:"),
        "expected authored line 4 in error, got: {err}"
    );

    // 6. Codex P2 regression: an authored spoofed `_nux_layer_uv` that ignores the
    //    sub-rect scale/clamp must NEVER publish with `supports_layer_subrect = true`.
    let spoofed_uv = r#"
fn _nux_layer_uv(uv: vec2<f32>) -> vec2<f32> {
    let _s = nux.time;
    return uv;
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, _nux_layer_uv(in.uv));
}
"#;
    let spoofed_pub = assemble_hook_wgsl_publish_artifact(
        spoofed_uv,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("authored _nux_layer_uv still compiles unrewritten");
    assert!(spoofed_pub.interface.reads.uses_layer);
    assert!(
        !spoofed_pub.interface.reads.supports_layer_subrect,
        "spoofed _nux_layer_uv must NEVER get supports_layer_subrect = true"
    );
    assert!(validate_wgsl_shader_rstb(&spoofed_pub.rstb).is_ok());

    // 7. Codex P2 regression: an unnamed `@group(0) @binding(1)` texture binding in a
    //    LayerEffect must NOT be marked `supports_layer_subrect = true`.
    let unnamed_layer_binding = r#"
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var source_sampler: sampler;
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(source, source_sampler, in.uv);
}
"#;
    let unnamed_pub = assemble_hook_wgsl_publish_artifact(
        unnamed_layer_binding,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("unnamed @group(0) @binding(1) LayerEffect compiles");
    assert!(
        !unnamed_pub.interface.reads.supports_layer_subrect,
        "unnamed @group(0) @binding(1) binding must keep supports_layer_subrect = false"
    );
    assert!(validate_wgsl_shader_rstb(&unnamed_pub.rstb).is_ok());

    // 8. LayerEffect that provably ignores `@group(0) @binding(1)` sets
    //    `supports_layer_subrect = true`.
    let no_layer = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.0, 1.0);
}
"#;
    let no_layer_pub = assemble_hook_wgsl_publish_artifact(
        no_layer,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("no-layer LayerEffect compiles");
    assert!(!no_layer_pub.interface.reads.uses_layer);
    assert!(no_layer_pub.interface.reads.supports_layer_subrect);
    assert!(validate_wgsl_shader_rstb(&no_layer_pub.rstb).is_ok());

    // 9. Codex P3 regression: existing 8-arg `NuxFrame(...)` positional constructors
    //    remain valid on both Surface and LayerEffect (falling back cleanly to the
    //    unexpanded 8-field NuxFrame struct).
    let ctor_surface = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let f = NuxFrame(0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0);
    return vec4<f32>(in.uv, f.width, 1.0);
}
"#;
    let surf_pub = assemble_hook_wgsl_publish_artifact(
        ctor_surface,
        ShaderHookKind::Surface,
        ShaderGeometryKind::Quad,
    )
    .expect("8-arg NuxFrame constructor must remain valid on Surface");
    assert!(validate_wgsl_shader_rstb(&surf_pub.rstb).is_ok());

    let ctor_layer = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let f = NuxFrame(0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0);
    return textureSample(nux_layer, nux_sampler, in.uv) * f.width;
}
"#;
    let layer_ctor_pub = assemble_hook_wgsl_publish_artifact(
        ctor_layer,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("8-arg NuxFrame constructor must fall back cleanly on LayerEffect");
    assert!(!layer_ctor_pub.interface.reads.supports_layer_subrect);
    assert!(validate_wgsl_shader_rstb(&layer_ctor_pub.rstb).is_ok());

    // 10. Codex Round-2 P2 regression: noncanonical Group 0 texture binding (e.g.
    //     `@group(0) @binding(4) var source: texture_2d<f32>`, which `shader_hook_runner`
    //     binds to `layer_canvas` as the first Group 0 sampled texture) must NOT get
    //     `supports_layer_subrect = true`.
    let noncanonical_g0_tex = r#"
@group(0) @binding(4) var source: texture_2d<f32>;
@group(0) @binding(5) var source_sampler: sampler;
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(source, source_sampler, in.uv);
}
"#;
    let noncanon_pub = assemble_hook_wgsl_publish_artifact(
        noncanonical_g0_tex,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("noncanonical @group(0) @binding(4) LayerEffect compiles");
    assert!(
        !noncanon_pub.interface.reads.supports_layer_subrect,
        "noncanonical Group 0 sampled texture must keep supports_layer_subrect = false"
    );
    assert!(validate_wgsl_shader_rstb(&noncanon_pub.rstb).is_ok());

    // 11. Codex Round-2 P2 regression: legacy layer-independent LayerEffect RSTBs
    //     compiled before bit 6 existed (`supports_layer_subrect == false`) must still
    //     pass `validate_wgsl_shader_rstb`, while tampering bit 6 = true on an unverified
    //     shader must still be rejected.
    {
        let mut legacy_rstb = no_layer_pub.rstb.clone();
        // Flip NXIF read_flags bit 6 (0x40) off inside the `NXIF` section payload.
        let nxif_pos = legacy_rstb
            .windows(4)
            .position(|w| w == b"NXIF")
            .expect("NXIF section present");
        // Section entry layout: tag[4] + version/flags... Actually locate `NXIF` header
        // magic inside the payload (payload starts with b"NXIF" magic + version(u8) + hook(u8) + geom(u8) + read_flags(u8)).
        let nxif_payload_magic = legacy_rstb[nxif_pos + 4..]
            .windows(4)
            .position(|w| w == b"NXIF")
            .map(|rel| nxif_pos + 4 + rel)
            .unwrap_or(nxif_pos);
        let read_flags_offset = nxif_payload_magic + 7;
        assert_ne!(
            legacy_rstb[read_flags_offset] & 0x40,
            0,
            "fresh no_layer artifact must have bit 6 set"
        );
        legacy_rstb[read_flags_offset] &= !0x40;
        assert!(
            validate_wgsl_shader_rstb(&legacy_rstb).is_ok(),
            "legacy layer-independent LayerEffect with bit 6 clear must remain valid"
        );

        let mut spoofed_flag_rstb = noncanon_pub.rstb.clone();
        let s_pos = spoofed_flag_rstb
            .windows(4)
            .position(|w| w == b"NXIF")
            .expect("NXIF section present");
        let s_magic = spoofed_flag_rstb[s_pos + 4..]
            .windows(4)
            .position(|w| w == b"NXIF")
            .map(|rel| s_pos + 4 + rel)
            .unwrap_or(s_pos);
        spoofed_flag_rstb[s_magic + 7] |= 0x40;
        assert!(
            validate_wgsl_shader_rstb(&spoofed_flag_rstb).is_err(),
            "tampered artifact claiming supports_layer_subrect=true without proof must be rejected"
        );
    }

    // 12. Codex Round-2 P2 regression: a user-defined function shadowing `textureSample`
    //     must NOT be rewritten through `_nux_layer_uv` (preserving authored `fract(uv)`
    //     wrapping semantics on out-of-range UVs).
    let shadowed_sample = r#"
fn textureSample(t: texture_2d<f32>, sm: sampler, uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(t, sm, fract(uv), 0.0);
}
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv * 2.0);
}
"#;
    let shadowed_pub = assemble_hook_wgsl_publish_artifact(
        shadowed_sample,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Quad,
    )
    .expect("shadowed fn textureSample must compile cleanly");
    assert!(shadowed_pub.interface.reads.uses_layer);
    assert!(
        !shadowed_pub.interface.reads.supports_layer_subrect,
        "shadowed fn textureSample must keep supports_layer_subrect = false"
    );
    assert!(
        !shadowed_pub
            .rstb
            .windows(b"_nux_layer_uv".len())
            .any(|w| w == b"_nux_layer_uv"),
        "shadowed fn textureSample must NOT emit _nux_layer_uv rewrite in published RSTB"
    );
    assert!(validate_wgsl_shader_rstb(&shadowed_pub.rstb).is_ok());

    // 13. Codex Round-3 P2 regression: custom-geometry LayerEffect declaring its own
    //     `@group(0) @binding(0) var<uniform> frame: NuxFrame;` must NOT get a duplicate
    //     `nux` binding injected at (0, 0), and must publish cleanly across all 4 targets
    //     (including GLSL/WebGL2).
    let custom_frame_binding = r#"
@group(0) @binding(0) var<uniform> frame: NuxFrame;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> NuxVert {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = pos[vid];
    var out: NuxVert;
    out.pos = vec4<f32>(p + vec2<f32>(frame.time * 0.0, 0.0), 0.0, 1.0);
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(nux_layer, nux_sampler, in.uv);
}
"#;
    let custom_pub = assemble_hook_wgsl_publish_artifact(
        custom_frame_binding,
        ShaderHookKind::LayerEffect,
        ShaderGeometryKind::Custom,
    )
    .expect("custom-geometry LayerEffect with authored @group(0) @binding(0) must publish");
    assert!(custom_pub.interface.reads.uses_layer);
    assert!(!custom_pub.interface.reads.supports_layer_subrect);
    assert!(validate_wgsl_shader_rstb(&custom_pub.rstb).is_ok());
}
