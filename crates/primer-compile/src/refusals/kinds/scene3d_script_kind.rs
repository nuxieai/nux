#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` script that does not declare a `Scene3D<Inputs>` /
/// `Scene3D<Inputs, Events>` factory, uses unsupported input or event kinds,
/// or references a `.wgsl` shader that is not a `Material3D` hook.
pub const SCENE3D_SCRIPT_KIND: Kind = Kind {
    id: "scene3d.script_kind",
    unit: Unit::Place,
    rule: "A `scene3d` script declares a `Scene3D<Inputs>` or `Scene3D<Inputs, Events>` factory with supported `Input<...>` and `Event<...>` types, and any `Material3D` shader must declare `/// @hook material3d` or `fn fs_material`.",
    fix: "Annotate the factory with `Scene3D<Inputs>` or `Scene3D<Inputs, Events>`, use supported input and event types, and mark `Material3D` shaders with `/// @hook material3d` and `fn fs_material`.",
    wrong: wrong_in(MAIN_NODE_SCRIPT, "scripts/arena.luau", "Node", 0, Stage::Checking),
    right: MAIN_SCENE3D_SCRIPT,
};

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

const MAIN_NODE_SCRIPT: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {}

return function(): Node<Inputs>
  return {}
end
",
    },
];

const MAIN_SCENE3D_SCRIPT: &[File] = &[
    File { path: "main.pr", text: MAIN },
    File {
        path: "scripts/arena.luau",
        text: "\
type Inputs = {}

return function(scene: Scene3D<Inputs>)
  return {}
end
",
    },
];
