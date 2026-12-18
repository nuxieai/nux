// Minimal resourceless GPU-canvas shader: a full-screen triangle in solid red.
// No UBO/geometry — positions derive from vertex_index, so it exercises the
// simplest assembler path (resourceless) and the smallest possible draw.
// Entry points must be vs_main / fs_main (the names nux_assemble_shader_asset uses).
@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(idx) - 1);
    let y = f32(i32(idx & 1u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(1.0, 0.0, 0.0, 1.0);
}
