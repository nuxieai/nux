#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A declarative `.wgsl` hook shader (`shader`, `shader-effect`, or
/// `shader-paint`) whose `@fragment` or `fn paint` returns non-premultiplied
/// alpha (`vec4<f32>(rgb, a)` where `a < 1.0` and `rgb` is not scaled by `a`).
pub const SHADER_NON_PREMULTIPLIED_ALPHA: Kind = Kind {
    id: "shader.non_premultiplied_alpha",
    unit: Unit::Place,
    rule: "A declarative shader's color output (`@fragment` or `fn paint`) is composited with premultiplied alpha, so non-opaque RGB must be scaled by alpha.",
    fix: "Multiply RGB by alpha before returning: `vec4<f32>(rgb * a, a)`.",
    wrong: wrong_in(MAIN_STRAIGHT_ALPHA, "shaders/glow.wgsl", "vec4<f32>(rgb, a)", 0, Stage::Checking),
    right: MAIN_PREMULTIPLIED_ALPHA,
};

const MAIN: &str = "\
use shader from \"nux/graphics\"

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

component Home
  props
    close: action
  view
    column
      shader \"shaders/glow.wgsl\" width=320 height=180
";

const MAIN_STRAIGHT_ALPHA: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "shaders/glow.wgsl",
        text: "\
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  let rgb = vec3<f32>(0.2, 0.6, 1.0);
  let a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
  return vec4<f32>(rgb, a);
}
",
    },
];

const MAIN_PREMULTIPLIED_ALPHA: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "shaders/glow.wgsl",
        text: "\
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
  let rgb = vec3<f32>(0.2, 0.6, 1.0);
  let a = 1.0 - smoothstep(0.2, 0.5, length(in.uv - vec2<f32>(0.5)));
  return vec4<f32>(rgb * a, a);
}
",
    },
];
