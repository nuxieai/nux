#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A `scene3d` with UI child elements beneath it. Refused at its tag.
pub const SCENE3D_CHILDREN: Kind = Kind {
    id: "scene3d.children",
    unit: Unit::Place,
    rule: "A `scene3d` holds no UI children beneath it: its 3D scene draws its box (only a `shader-effect` may be nested).",
    fix: "To lay UI controls or HUD overlays over a `scene3d`, put the `scene3d` and them in a `stack`.",
    wrong: wrong(MAIN_SCENE3D_HOLDS, "scene3d", 1, Stage::Checking),
    right: MAIN_SCENE3D_STACKED,
};

const SCRIPT_ARENA: &str = "\
return function(scene: Scene3D<{}>)
  return {}
end
";

const MAIN_SCENE3D_HOLDS: &[File] = &[
    File {
        path: "main.pr",
        text: "\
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
        text \"Score\"
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];

const MAIN_SCENE3D_STACKED: &[File] = &[
    File {
        path: "main.pr",
        text: "\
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
      stack
        scene3d \"scripts/arena.luau\" width=320 height=200
        text \"Score\"
",
    },
    File { path: "scripts/arena.luau", text: SCRIPT_ARENA },
];
