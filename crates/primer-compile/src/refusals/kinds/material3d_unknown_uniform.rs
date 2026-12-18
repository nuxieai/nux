#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `mat:set("name", ...)` call on a local bound from `scene:material("...")`
/// whose uniform name is not declared in that `.wgsl`'s `struct Inputs`.
pub const MATERIAL3D_UNKNOWN_UNIFORM: Kind = Kind {
    id: "material3d.unknown_uniform",
    unit: Unit::Place,
    rule: "Every `mat:set(\"name\", ...)` call on a `Material3D` must name a uniform field declared in that shader's `struct Inputs`.",
    fix: "Pass a uniform name declared in the material's `struct Inputs`, or declare the field in the `.wgsl` file.",
    wrong: wrong_in(MAIN_UNKNOWN_UNIFORM, "scripts/arena.luau", "\"disolve\"", 0, Stage::Checking),
    right: MAIN_KNOWN_UNIFORM,
};

const DISSOLVE_WGSL: &str = "\
/// @hook material3d
struct Inputs {
  /// default=0.0 range=0..1
  dissolve: f32,
}

fn fs_material(in: NuxFrag3d) -> NuxMaterialOut {
  var mat = nux_pbr_default(in);
  mat.roughness = input.dissolve;
  return mat;
}
";

const MAIN: &str = "\
use scene3d from \"nux/graphics\"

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
      scene3d \"scripts/arena.luau\" width=320 height=200
";

const MAIN_UNKNOWN_UNIFORM: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File { path: "shaders/dissolve.wgsl", text: DISSOLVE_WGSL },
    File {
        path: "scripts/arena.luau",
        text: "\
return function(scene: Scene3D<{}>)
  local mat = scene:material(\"shaders/dissolve.wgsl\")
  mat:set(\"disolve\", 0.4)
  return {}
end
",
    },
];

const MAIN_KNOWN_UNIFORM: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File { path: "shaders/dissolve.wgsl", text: DISSOLVE_WGSL },
    File {
        path: "scripts/arena.luau",
        text: "\
return function(scene: Scene3D<{}>)
  local mat = scene:material(\"shaders/dissolve.wgsl\")
  mat:set(\"dissolve\", 0.4)
  return {}
end
",
    },
];
