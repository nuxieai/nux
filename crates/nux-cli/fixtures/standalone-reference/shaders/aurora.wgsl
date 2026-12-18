struct Inputs {
  /// default=0.6 range=0..3
  speed: f32,
  /// color default=#2288cc
  tint: vec4<f32>,
  /// bool default=true
  enabled: u32,
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  let drift = vec2<f32>(nux.time * input.speed, 0.0);
  let n = nux_fbm2d(in.uv * 4.0 + drift);
  let power = select(0.25, 1.0, input.enabled != 0u);
  let base = mix(vec3<f32>(0.08, 0.12, 0.22), input.tint.rgb, clamp(0.35 + 0.55 * n, 0.0, 1.0) * power);
  return vec4<f32>(base, 1.0);
}
